use std::fmt::Write as _;

use agent_runner_config::ContextLevel;
use agent_runner_core::text::estimate_tokens;
use agent_runner_core::{DocumentKind, MemoryKind, Project, Task};
use agent_runner_store::Store;
use serde::Serialize;

use crate::EngineResult;
use crate::instructions::{ProviderInstructions, instruction_entries, prompt_pointer};

pub const DEFAULT_BUDGET_TOKENS: usize = 6_000;

#[derive(Debug, Clone, Serialize)]
pub struct ContextSection {
    pub title: String,
    pub body: String,
    pub tokens: usize,
    pub sources: Vec<String>,
    pub required: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ContextPacket {
    pub budget_tokens: usize,
    pub total_tokens: usize,
    pub sections: Vec<ContextSection>,
    pub omitted: Vec<String>,
}

impl ContextPacket {
    pub fn render(&self) -> String {
        let mut out = String::new();
        for section in &self.sections {
            let _ = writeln!(
                out,
                "### {}\n\n{}\n",
                section.title,
                section.body.trim_end()
            );
        }
        out
    }
}

fn section(
    title: &str,
    body: String,
    sources: Vec<String>,
    required: bool,
) -> Option<ContextSection> {
    let body = body.trim().to_string();
    (!body.is_empty()).then(|| ContextSection {
        title: title.to_string(),
        tokens: estimate_tokens(&body) + estimate_tokens(title) + 4,
        body,
        sources,
        required,
    })
}

fn truncate_to_tokens(text: &str, tokens: usize) -> String {
    let max_chars = tokens.saturating_mul(4);
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let cut: String = text.chars().take(max_chars.saturating_sub(40)).collect();
    format!("{cut}\n[truncated to fit the context budget]")
}

/// Builds the context added to a task prompt. The agent runs inside the repository and reads it
/// itself, so the packet carries only what it can't see there: earlier attempts at this task,
/// prerequisites and Agent Runner's memory. Other tasks' blockers and checkpoints are left out on
/// purpose; injecting them led agents to report the same blocker for unrelated tasks.
pub fn build_packet(
    store: &Store,
    project: &Project,
    task: &Task,
    budget_tokens: usize,
    level: ContextLevel,
    provider: Option<ProviderInstructions<'_>>,
) -> EngineResult<ContextPacket> {
    let mut candidates: Vec<ContextSection> = Vec::new();
    let standard = level == ContextLevel::Standard;

    // With a known provider, only files it won't read itself are named; otherwise all of them.
    let pointer = match (standard, provider) {
        (false, _) => None,
        (true, Some(provider)) => prompt_pointer(&instruction_entries(store, project, provider)?),
        (true, None) => {
            let paths: Vec<String> = store
                .list_documents(project.id, Some(DocumentKind::Instructions))?
                .into_iter()
                .map(|doc| doc.path)
                .collect();
            (!paths.is_empty()).then(|| {
                (
                    format!(
                        "Follow the repository's agent instructions. Your tool may already load some of them automatically: {}",
                        paths.join(", ")
                    ),
                    paths,
                )
            })
        }
    };
    if let Some((body, paths)) = pointer {
        candidates.extend(section("Project instructions", body, paths, true));
    }

    let graph = store.task_graph(project.id)?;
    let dependency_ids: Vec<i64> = if standard {
        graph.dependencies_of(task.id).collect()
    } else {
        Vec::new()
    };
    if !dependency_ids.is_empty() {
        let mut body = String::new();
        let mut sources = Vec::new();
        for id in dependency_ids {
            let dependency = store.task(id)?;
            let checkpoint = store
                .checkpoints(project.id, Some(id), 1)?
                .into_iter()
                .next()
                .map(|c| c.summary)
                .unwrap_or_default();
            let _ = writeln!(
                body,
                "- {} {} [{}] {}",
                dependency.key,
                dependency.title,
                dependency.status,
                checkpoint.lines().next().unwrap_or("")
            );
            sources.push(format!("task:{}", dependency.key));
        }
        candidates.extend(section("Completed prerequisites", body, sources, true));
    }

    let failures = store.list_memories(project.id, &[MemoryKind::Failure], Some(task.id), 3)?;
    if !failures.is_empty() {
        let mut body = String::from(
            "Earlier attempts at this task did not pass. Avoid repeating these failures:\n",
        );
        let mut sources = Vec::new();
        for memory in &failures {
            let _ = writeln!(
                body,
                "\n- {}\n{}",
                memory.title,
                truncate_to_tokens(&memory.body, 400)
            );
            sources.push(format!("memory:{}", memory.id));
        }
        candidates.extend(section("Previous attempts", body, sources, true));
    }

    let query = format!("{} {}", task.title, task.labels.join(" "));
    let related: Vec<_> = if standard {
        store
            .search_memories(project.id, &query, &[], 12)?
            .into_iter()
            .filter(|hit| {
                !hit.memory.stale
                    && hit.memory.task_id != Some(task.id)
                    && !matches!(
                        hit.memory.kind,
                        MemoryKind::Episodic | MemoryKind::Failure | MemoryKind::Working
                    )
            })
            .take(5)
            .collect()
    } else {
        Vec::new()
    };
    if !related.is_empty() {
        let mut body = String::new();
        let mut sources = Vec::new();
        for hit in related {
            let preview: String = hit.memory.body.chars().take(300).collect();
            let _ = writeln!(
                body,
                "- [{}] {}: {}",
                hit.memory.kind,
                hit.memory.title,
                preview.replace('\n', " ")
            );
            sources.push(format!("memory:{}", hit.memory.id));
        }
        candidates.extend(section("Relevant project memory", body, sources, false));
    }

    if !task.source_refs.is_empty() {
        candidates.extend(section(
            "Source references",
            task.source_refs
                .iter()
                .map(|r| format!("- {r}"))
                .collect::<Vec<_>>()
                .join("\n"),
            task.source_refs.clone(),
            false,
        ));
    }

    let mut sections = Vec::new();
    let mut omitted = Vec::new();
    let mut total = 0;
    for mut candidate in candidates {
        let remaining = budget_tokens.saturating_sub(total);
        if candidate.tokens <= remaining {
            total += candidate.tokens;
            sections.push(candidate);
        } else if candidate.required && remaining > 50 {
            candidate.body = truncate_to_tokens(&candidate.body, remaining - 20);
            candidate.tokens = estimate_tokens(&candidate.body) + 20;
            total += candidate.tokens;
            sections.push(candidate);
        } else {
            omitted.push(candidate.title);
        }
    }
    Ok(ContextPacket {
        budget_tokens,
        total_tokens: total,
        sections,
        omitted,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_runner_core::Provenance;
    use agent_runner_store::{NewMemory, NewProject, NewTask};

    #[test]
    fn packet_includes_failures_and_respects_budget() {
        let mut store = Store::open_in_memory().expect("store");
        let project = store
            .insert_project(&NewProject {
                name: "Ctx".into(),
                root_path: "/ctx".into(),
                description: Some("Context test".into()),
                ..NewProject::default()
            })
            .expect("project");
        let task = store
            .create_task(project.id, &NewTask::titled("Implement parser"))
            .expect("task");
        store
            .add_memory(&NewMemory {
                project_id: project.id,
                kind: MemoryKind::Failure,
                title: "CTX-1 attempt 1 failed".into(),
                body: "test failed: expected 3 got 2".into(),
                tags: vec![],
                provenance: Provenance::default(),
                task_id: Some(task.id),
            })
            .expect("memory");
        store
            .add_memory(&NewMemory {
                project_id: project.id,
                kind: MemoryKind::Architectural,
                title: "Parser lives in core".into(),
                body: "parser modules must stay free of IO ".repeat(400),
                tags: vec![],
                provenance: Provenance::default(),
                task_id: None,
            })
            .expect("memory");
        let packet = build_packet(&store, &project, &task, 6_000, ContextLevel::Standard, None)
            .expect("packet");
        let titles: Vec<&str> = packet.sections.iter().map(|s| s.title.as_str()).collect();
        assert!(titles.contains(&"Previous attempts"));
        assert!(titles.contains(&"Relevant project memory"));
        assert!(packet.render().contains("expected 3 got 2"));
        let tight = build_packet(&store, &project, &task, 60, ContextLevel::Standard, None)
            .expect("packet");
        assert!(tight.total_tokens <= 120);
        assert!(!tight.omitted.is_empty());
        let minimal = build_packet(&store, &project, &task, 6_000, ContextLevel::Minimal, None)
            .expect("packet");
        let titles: Vec<&str> = minimal.sections.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, vec!["Previous attempts"]);
    }

    #[test]
    fn other_tasks_blockers_and_run_history_stay_out() {
        let mut store = Store::open_in_memory().expect("store");
        let project = store
            .insert_project(&NewProject {
                name: "Ctx".into(),
                root_path: "/ctx".into(),
                ..NewProject::default()
            })
            .expect("project");
        let first = store
            .create_task(project.id, &NewTask::titled("Audit provider tests"))
            .expect("task");
        let second = store
            .create_task(project.id, &NewTask::titled("Reconcile provider branches"))
            .expect("task");
        store
            .add_memory(&NewMemory {
                project_id: project.id,
                kind: MemoryKind::Episodic,
                title: "CTX-1 blocked".into(),
                body: "provider tests need Credential Manager".into(),
                tags: vec![],
                provenance: Provenance::default(),
                task_id: Some(first.id),
            })
            .expect("memory");
        let packet = build_packet(
            &store,
            &project,
            &second,
            6_000,
            ContextLevel::Standard,
            None,
        )
        .expect("packet");
        assert!(
            !packet.render().contains("Credential Manager"),
            "{}",
            packet.render()
        );
    }
}

#[cfg(test)]
mod instruction_tests {
    use agent_runner_config::ContextLevel;
    use agent_runner_providers::instructions::InstructionSettings;
    use agent_runner_store::{NewProject, NewTask, Store};

    use super::build_packet;
    use crate::instructions::ProviderInstructions;

    #[test]
    fn prompts_name_only_instruction_files_the_provider_skips() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("AGENTS.md"), "Use the shared conventions.").expect("write");
        std::fs::write(dir.path().join("CLAUDE.md"), "@AGENTS.md\n").expect("write");
        let mut store = Store::open_in_memory().expect("store");
        let project = store
            .insert_project(&NewProject {
                name: "Ctx".into(),
                root_path: dir.path().to_string_lossy().to_string(),
                ..NewProject::default()
            })
            .expect("project");
        crate::registry::refresh_project(&mut store, &project).expect("refresh");
        let task = store
            .create_task(project.id, &NewTask::titled("Add totals"))
            .expect("task");
        let settings = InstructionSettings::default();
        let with = |provider: &str| {
            build_packet(
                &store,
                &project,
                &task,
                6_000,
                ContextLevel::Standard,
                Some(ProviderInstructions {
                    provider,
                    settings: &settings,
                }),
            )
            .expect("packet")
        };
        let codex = with("codex");
        let section = codex
            .sections
            .iter()
            .find(|section| section.title == "Project instructions")
            .expect("codex doesn't read CLAUDE.md");
        assert_eq!(section.sources, vec!["CLAUDE.md".to_string()]);
        // Claude Code reads CLAUDE.md, which imports AGENTS.md: nothing to point to.
        let claude = with("claude");
        assert!(
            claude
                .sections
                .iter()
                .all(|section| section.title != "Project instructions"),
            "{:?}",
            claude.sections
        );
    }
}

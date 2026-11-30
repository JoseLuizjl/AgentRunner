use std::fmt::Write as _;

use agent_runner_core::text::estimate_tokens;
use agent_runner_core::{DocumentKind, MemoryKind, Project, Task, TaskStatus};
use agent_runner_store::Store;
use serde::Serialize;

use crate::EngineResult;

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

pub fn build_packet(
    store: &Store,
    project: &Project,
    task: &Task,
    budget_tokens: usize,
) -> EngineResult<ContextPacket> {
    let mut candidates: Vec<ContextSection> = Vec::new();

    let mut identity = format!("{} ({})", project.name, project.root_path);
    if let Some(description) = &project.description {
        let _ = write!(identity, "\n{description}");
    }
    if !project.stack.is_empty() {
        let _ = write!(identity, "\nStack: {}", project.stack.join(", "));
    }
    candidates.extend(section(
        "Project",
        identity,
        vec![format!("project:{}", project.slug)],
        true,
    ));

    let instructions = store.list_documents(project.id, Some(DocumentKind::Instructions))?;
    if !instructions.is_empty() {
        let paths: Vec<String> = instructions.iter().map(|doc| doc.path.clone()).collect();
        let body = format!(
            "Follow the repository's agent instructions. Your tool may already load some of them automatically: {}",
            paths.join(", ")
        );
        candidates.extend(section("Project instructions", body, paths, true));
    }

    let graph = store.task_graph(project.id)?;
    let dependency_ids: Vec<i64> = graph.dependencies_of(task.id).collect();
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
    let related: Vec<_> = store
        .search_memories(project.id, &query, &[], 8)?
        .into_iter()
        .filter(|hit| !hit.memory.stale && hit.memory.task_id != Some(task.id))
        .take(5)
        .collect();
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

    if let Some(checkpoint) = store.checkpoints(project.id, None, 1)?.into_iter().next()
        && checkpoint.task_id != Some(task.id)
    {
        candidates.extend(section(
            "Latest checkpoint",
            checkpoint.summary.clone(),
            vec![format!("checkpoint:{}", checkpoint.id)],
            false,
        ));
    }

    let open_blockers: Vec<Task> = store
        .list_tasks(
            project.id,
            &agent_runner_store::TaskFilter {
                statuses: vec![TaskStatus::Blocked],
                ..Default::default()
            },
        )?
        .into_iter()
        .take(5)
        .collect();
    if !open_blockers.is_empty() {
        let body = open_blockers
            .iter()
            .map(|t| {
                format!(
                    "- {} {}: {}",
                    t.key,
                    t.title,
                    t.blocked_reason.clone().unwrap_or_default()
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        candidates.extend(section(
            "Known blockers elsewhere in the project",
            body,
            vec![],
            false,
        ));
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
        let packet = build_packet(&store, &project, &task, 6_000).expect("packet");
        let titles: Vec<&str> = packet.sections.iter().map(|s| s.title.as_str()).collect();
        assert!(titles.contains(&"Previous attempts"));
        assert!(titles.contains(&"Relevant project memory"));
        assert!(packet.render().contains("expected 3 got 2"));
        let tight = build_packet(&store, &project, &task, 60).expect("packet");
        assert!(tight.total_tokens <= 120);
        assert!(!tight.omitted.is_empty());
    }
}

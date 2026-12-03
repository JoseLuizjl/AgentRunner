use std::fmt::Write as _;
use std::path::Path;

use agent_runner_config::normalize_path;
use agent_runner_core::text::estimate_tokens;
use agent_runner_core::{MemoryKind, Project, TaskStatus};
use agent_runner_store::{Store, TaskFilter};
use serde::Serialize;

use crate::organizer;
use crate::{EngineError, EngineResult};

const MAX_EXPANDED_CHARS: usize = 40_000;

#[derive(Debug, Clone, Serialize)]
pub struct KnowledgeHit {
    pub reference: String,
    pub kind: String,
    pub title: String,
    pub snippet: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub similarity: Option<f32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct KnowledgeItem {
    pub reference: String,
    pub title: String,
    pub body: String,
    pub tokens: usize,
    pub truncated: bool,
}

pub fn search(
    store: &Store,
    project: &Project,
    query: &str,
    limit: usize,
) -> EngineResult<Vec<KnowledgeHit>> {
    let mut hits = Vec::new();
    for hit in store.search_memories(project.id, query, &[], limit)? {
        if hit.memory.stale {
            continue;
        }
        hits.push(KnowledgeHit {
            reference: format!("memory:{}", hit.memory.id),
            kind: format!("memory/{}", hit.memory.kind),
            title: hit.memory.title,
            snippet: hit.snippet,
            similarity: None,
        });
    }
    for hit in store.search_documents(project.id, query, limit)? {
        hits.push(KnowledgeHit {
            reference: format!("doc:{}", hit.document.path),
            kind: format!("document/{}", hit.document.kind),
            title: hit
                .document
                .title
                .unwrap_or_else(|| hit.document.path.clone()),
            snippet: hit.snippet,
            similarity: None,
        });
    }
    let terms: Vec<String> = query
        .split_whitespace()
        .map(|term| term.to_lowercase())
        .filter(|term| term.len() >= 3)
        .collect();
    if !terms.is_empty() {
        for task in store.list_tasks(project.id, &TaskFilter::default())? {
            let haystack = format!(
                "{} {}",
                task.title,
                task.description.clone().unwrap_or_default()
            )
            .to_lowercase();
            if terms.iter().any(|term| haystack.contains(term)) {
                hits.push(KnowledgeHit {
                    reference: format!("task:{}", task.key),
                    kind: format!("task/{}", task.status),
                    title: task.title.clone(),
                    snippet: task
                        .description
                        .clone()
                        .unwrap_or_default()
                        .chars()
                        .take(160)
                        .collect(),
                    similarity: None,
                });
            }
        }
    }
    hits.truncate(limit.max(1) * 3);
    Ok(hits)
}

pub struct SemanticSearch {
    pub hits: Vec<KnowledgeHit>,
    pub semantic: bool,
    pub note: Option<String>,
}

pub fn search_with(
    store: &mut Store,
    project: &Project,
    query: &str,
    limit: usize,
    embedder: Option<&crate::semantic::Embedder>,
) -> EngineResult<SemanticSearch> {
    let lexical = search(store, project, query, limit)?;
    let Some(embedder) = embedder else {
        return Ok(SemanticSearch {
            hits: lexical,
            semantic: false,
            note: None,
        });
    };
    let ranked = crate::semantic::sync(store, embedder, project.id, 500)
        .and_then(|_| crate::semantic::rank(store, embedder, project.id, query, limit));
    let ranked = match ranked {
        Ok(ranked) => ranked,
        Err(error) => {
            return Ok(SemanticSearch {
                hits: lexical,
                semantic: false,
                note: Some(format!(
                    "semantic search unavailable, showing full-text results: {error}"
                )),
            });
        }
    };
    let mut hits: Vec<KnowledgeHit> = ranked
        .into_iter()
        .map(|(memory, similarity)| KnowledgeHit {
            reference: format!("memory:{}", memory.id),
            kind: format!("memory/{}", memory.kind),
            title: memory.title,
            snippet: memory.body.chars().take(160).collect(),
            similarity: Some(similarity),
        })
        .collect();
    for hit in lexical {
        if !hits
            .iter()
            .any(|existing| existing.reference == hit.reference)
        {
            hits.push(hit);
        }
    }
    Ok(SemanticSearch {
        hits,
        semantic: true,
        note: None,
    })
}

fn limit_body(body: String) -> (String, bool) {
    if body.chars().count() > MAX_EXPANDED_CHARS {
        (body.chars().take(MAX_EXPANDED_CHARS).collect(), true)
    } else {
        (body, false)
    }
}

pub fn expand(store: &Store, project: &Project, reference: &str) -> EngineResult<KnowledgeItem> {
    let (kind, value) = reference
        .split_once(':')
        .ok_or_else(|| EngineError::Invalid(format!("references look like memory:12, doc:README.md, task:AR-3 or checkpoint:4 (got '{reference}')")))?;
    let (title, body) = match kind {
        "memory" => {
            let id: i64 = value
                .parse()
                .map_err(|_| EngineError::Invalid(format!("invalid memory id '{value}'")))?;
            let memory = store.memory(id)?;
            if memory.project_id != project.id {
                return Err(EngineError::NotFound(format!(
                    "memory #{id} does not belong to {}",
                    project.slug
                )));
            }
            let provenance = memory
                .provenance
                .reference
                .clone()
                .map(|r| format!("\n\nSource: {r}"))
                .unwrap_or_default();
            (
                memory.title,
                format!("[{}] {}{provenance}", memory.kind, memory.body),
            )
        }
        "doc" => {
            let root = normalize_path(Path::new(&project.root_path))?;
            let candidate = normalize_path(&root.join(value)).map_err(|_| {
                EngineError::NotFound(format!("{value} does not exist in {}", project.slug))
            })?;
            if !candidate.starts_with(&root) {
                return Err(EngineError::Invalid(format!(
                    "{value} is outside the project directory"
                )));
            }
            let known = store
                .list_documents(project.id, None)?
                .into_iter()
                .any(|doc| doc.path == value.replace('\\', "/"));
            if !known {
                return Err(EngineError::NotFound(format!(
                    "{value} is not an indexed document; run `agent-runner project refresh`"
                )));
            }
            let text = std::fs::read_to_string(&candidate).map_err(|error| {
                EngineError::Invalid(format!("{value} cannot be read as text: {error}"))
            })?;
            (value.to_string(), text)
        }
        "task" => {
            let view = organizer::task_view(store, project, value)?;
            let task = view.task;
            let mut body = format!(
                "{} [{}] priority {}\n",
                task.key, task.status, task.priority
            );
            if let Some(description) = &task.description {
                let _ = writeln!(body, "\n{description}");
            }
            if !task.acceptance_criteria.is_empty() {
                let _ = writeln!(body, "\nAcceptance criteria:");
                for criterion in &task.acceptance_criteria {
                    let _ = writeln!(body, "- {criterion}");
                }
            }
            for dependency in &view.dependencies {
                let _ = writeln!(
                    body,
                    "Depends on {} {} [{}]",
                    dependency.key, dependency.title, dependency.status
                );
            }
            for verification in view.verifications.iter().take(3) {
                let state = if verification.passed {
                    "passed"
                } else {
                    "failed"
                };
                let _ = writeln!(
                    body,
                    "Verification #{} {} `{}` {state}",
                    verification.id, verification.gate, verification.command
                );
            }
            (task.title, body)
        }
        "checkpoint" => {
            let id: i64 = value
                .parse()
                .map_err(|_| EngineError::Invalid(format!("invalid checkpoint id '{value}'")))?;
            let checkpoint = store.checkpoint(project.id, id)?.ok_or_else(|| {
                EngineError::NotFound(format!("checkpoint #{id} not found in {}", project.slug))
            })?;
            (format!("Checkpoint #{id}"), checkpoint.summary)
        }
        other => {
            return Err(EngineError::Invalid(format!(
                "unknown reference type '{other}'"
            )));
        }
    };
    let (body, truncated) = limit_body(body);
    Ok(KnowledgeItem {
        reference: reference.to_string(),
        tokens: estimate_tokens(&body),
        title,
        body,
        truncated,
    })
}

pub fn handoff(store: &Store, project: &Project) -> EngineResult<String> {
    let tasks = store.list_tasks(project.id, &TaskFilter::default())?;
    let count = |status: TaskStatus| tasks.iter().filter(|task| task.status == status).count();
    let mut out = format!("# Handoff: {}\n\n", project.name);
    let _ = writeln!(
        out,
        "Tasks: {} completed, {} open, {} in progress, {} blocked, {} failed (of {}).",
        count(TaskStatus::Completed),
        count(TaskStatus::Pending) + count(TaskStatus::Retrying),
        count(TaskStatus::Running) + count(TaskStatus::Verifying),
        count(TaskStatus::Blocked),
        count(TaskStatus::Failed),
        tasks.len()
    );
    let active: Vec<_> = tasks
        .iter()
        .filter(|task| task.status.is_active())
        .collect();
    if !active.is_empty() {
        let _ = writeln!(out, "\n## In progress\n");
        for task in active {
            let _ = writeln!(out, "- {} {}", task.key, task.title);
        }
    }
    let next = organizer::next_task(store, project, &Default::default())?;
    if let Some(task) = &next.task {
        let _ = writeln!(
            out,
            "\n## Next actionable task\n\n- {} {} (priority {})",
            task.key, task.title, task.priority
        );
    }
    let blocked: Vec<_> = tasks
        .iter()
        .filter(|task| task.status == TaskStatus::Blocked)
        .take(5)
        .collect();
    if !blocked.is_empty() {
        let _ = writeln!(out, "\n## Blockers\n");
        for task in blocked {
            let _ = writeln!(
                out,
                "- {} {}: {}",
                task.key,
                task.title,
                task.blocked_reason.clone().unwrap_or_default()
            );
        }
    }
    let checkpoints = store.checkpoints(project.id, None, 3)?;
    if !checkpoints.is_empty() {
        let _ = writeln!(out, "\n## Recent checkpoints\n");
        for checkpoint in checkpoints {
            let _ = writeln!(
                out,
                "- {} {}",
                checkpoint.created_at.format("%Y-%m-%d %H:%M"),
                checkpoint.summary.lines().next().unwrap_or_default()
            );
        }
    }
    let failures = store.list_memories(project.id, &[MemoryKind::Failure], None, 3)?;
    if !failures.is_empty() {
        let _ = writeln!(out, "\n## Recent failures\n");
        for memory in failures {
            let _ = writeln!(out, "- {} (memory:{})", memory.title, memory.id);
        }
    }
    let _ = writeln!(
        out,
        "\nUse `agent-runner context search <terms>` and `agent-runner context get <reference>` for details."
    );
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_runner_core::Provenance;
    use agent_runner_store::{NewDocument, NewMemory, NewProject, NewTask};

    #[test]
    fn searches_and_expands_references_within_the_project() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join("GUIDE.md"),
            "# Guide\n\nThe scheduler picks ready tasks.",
        )
        .expect("write");
        let root = normalize_path(dir.path()).expect("root");
        let mut store = Store::open_in_memory().expect("store");
        let project = store
            .insert_project(&NewProject {
                name: "Know".into(),
                root_path: root.to_string_lossy().to_string(),
                ..NewProject::default()
            })
            .expect("project");
        store
            .upsert_document(
                project.id,
                &NewDocument {
                    path: "GUIDE.md".into(),
                    kind: agent_runner_core::DocumentKind::Guide,
                    trust: agent_runner_core::Trust::Repository,
                    title: Some("Guide".into()),
                    size_bytes: 10,
                    content_hash: "h".into(),
                    modified_at: None,
                    body: Some("The scheduler picks ready tasks.".into()),
                },
            )
            .expect("doc");
        let (memory, _) = store
            .add_memory(&NewMemory {
                project_id: project.id,
                kind: MemoryKind::Architectural,
                title: "Scheduler design".into(),
                body: "Deterministic ranking".into(),
                tags: vec![],
                provenance: Provenance::default(),
                task_id: None,
            })
            .expect("memory");
        store
            .create_task(project.id, &NewTask::titled("Tune the scheduler"))
            .expect("task");
        let hits = search(&store, &project, "scheduler", 5).expect("search");
        let references: Vec<&str> = hits.iter().map(|hit| hit.reference.as_str()).collect();
        assert!(references.contains(&format!("memory:{}", memory.id).as_str()));
        assert!(references.contains(&"doc:GUIDE.md"));
        assert!(references.contains(&"task:KNO-1"));
        assert!(
            expand(&store, &project, "doc:GUIDE.md")
                .expect("doc")
                .body
                .contains("ready tasks")
        );
        assert!(expand(&store, &project, "doc:../outside.md").is_err());
        assert!(
            expand(&store, &project, "task:KNO-1")
                .expect("task")
                .body
                .contains("KNO-1")
        );
        assert!(
            handoff(&store, &project)
                .expect("handoff")
                .contains("Next actionable task")
        );
    }
}

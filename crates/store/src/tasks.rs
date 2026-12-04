use agent_runner_core::{
    BlockerKind, CompletionSource, DomainError, EvidenceKind, Feature, FeatureEvidence,
    FeatureMaturity, Milestone, Priority, Task, TaskGraph, TaskKind, TaskStatus,
};
use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, Row, Transaction, params};
use serde::Serialize;

use crate::rows::{
    enumeration, format_timestamp, json, now_text, optional_enumeration, optional_timestamp,
    timestamp, to_json,
};
use crate::{Store, StoreError, StoreResult};

#[derive(Debug, Clone)]
pub struct NewTask {
    pub title: String,
    pub description: Option<String>,
    pub kind: TaskKind,
    pub priority: Priority,
    pub feature_id: Option<i64>,
    pub milestone_id: Option<i64>,
    pub parent_id: Option<i64>,
    pub labels: Vec<String>,
    pub acceptance_criteria: Vec<String>,
    pub source_refs: Vec<String>,
    pub source_hash: Option<String>,
    pub max_attempts: u32,
    pub status: TaskStatus,
}

impl NewTask {
    pub fn titled(title: impl Into<String>) -> Self {
        NewTask {
            title: title.into(),
            description: None,
            kind: TaskKind::Task,
            priority: Priority::Medium,
            feature_id: None,
            milestone_id: None,
            parent_id: None,
            labels: Vec::new(),
            acceptance_criteria: Vec::new(),
            source_refs: Vec::new(),
            source_hash: None,
            max_attempts: 3,
            status: TaskStatus::Pending,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct TaskPatch {
    pub title: Option<String>,
    pub description: Option<String>,
    pub kind: Option<TaskKind>,
    pub priority: Option<Priority>,
    pub labels: Option<Vec<String>>,
    pub acceptance_criteria: Option<Vec<String>>,
    pub feature_id: Option<Option<i64>>,
    pub milestone_id: Option<Option<i64>>,
    pub max_attempts: Option<u32>,
}

#[derive(Debug, Clone, Default)]
pub struct TaskFilter {
    pub statuses: Vec<TaskStatus>,
    pub label: Option<String>,
    pub milestone_id: Option<i64>,
    pub feature_id: Option<i64>,
    pub keys: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TaskHistoryEntry {
    pub from_status: Option<TaskStatus>,
    pub to_status: TaskStatus,
    pub reason: Option<String>,
    pub actor: String,
    pub run_id: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct NewMilestone {
    pub title: String,
    pub description: Option<String>,
    pub key: Option<String>,
    pub source_ref: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NewFeature {
    pub title: String,
    pub description: Option<String>,
    pub maturity: FeatureMaturity,
    pub milestone_id: Option<i64>,
    pub source_ref: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NewRequirement {
    pub title: String,
    pub body: Option<String>,
    pub feature_id: Option<i64>,
    pub source_ref: Option<String>,
    pub content_hash: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Requirement {
    pub id: i64,
    pub project_id: i64,
    pub key: String,
    pub title: String,
    pub body: Option<String>,
    pub status: String,
    pub feature_id: Option<i64>,
    pub source_ref: Option<String>,
    pub content_hash: String,
    pub created_at: DateTime<Utc>,
}

fn task_from_row(row: &Row<'_>) -> rusqlite::Result<Task> {
    Ok(Task {
        id: row.get("id")?,
        project_id: row.get("project_id")?,
        key: row.get("key")?,
        title: row.get("title")?,
        description: row.get("description")?,
        kind: enumeration(row, "kind")?,
        priority: enumeration(row, "priority")?,
        status: enumeration(row, "status")?,
        feature_id: row.get("feature_id")?,
        milestone_id: row.get("milestone_id")?,
        parent_id: row.get("parent_id")?,
        labels: json(row, "labels")?,
        acceptance_criteria: json(row, "acceptance_criteria")?,
        source_refs: json(row, "source_refs")?,
        attempts: row.get("attempts")?,
        max_attempts: row.get("max_attempts")?,
        continuations: row.get("continuations")?,
        not_before: optional_timestamp(row, "not_before")?,
        blocked_reason: row.get("blocked_reason")?,
        blocker_kind: optional_enumeration::<BlockerKind>(row, "blocker_kind")?,
        lease_owner: row.get("lease_owner")?,
        lease_expires_at: optional_timestamp(row, "lease_expires_at")?,
        completion_source: optional_enumeration::<CompletionSource>(row, "completion_source")?,
        position: row.get("position")?,
        created_at: timestamp(row, "created_at")?,
        updated_at: timestamp(row, "updated_at")?,
        completed_at: optional_timestamp(row, "completed_at")?,
    })
}

fn milestone_from_row(row: &Row<'_>) -> rusqlite::Result<Milestone> {
    Ok(Milestone {
        id: row.get("id")?,
        project_id: row.get("project_id")?,
        key: row.get("key")?,
        title: row.get("title")?,
        description: row.get("description")?,
        position: row.get("position")?,
        status: row.get("status")?,
        source_ref: row.get("source_ref")?,
        created_at: timestamp(row, "created_at")?,
    })
}

fn feature_from_row(row: &Row<'_>) -> rusqlite::Result<Feature> {
    Ok(Feature {
        id: row.get("id")?,
        project_id: row.get("project_id")?,
        key: row.get("key")?,
        title: row.get("title")?,
        description: row.get("description")?,
        maturity: enumeration(row, "maturity")?,
        milestone_id: row.get("milestone_id")?,
        source_ref: row.get("source_ref")?,
        created_at: timestamp(row, "created_at")?,
        updated_at: timestamp(row, "updated_at")?,
    })
}

fn requirement_from_row(row: &Row<'_>) -> rusqlite::Result<Requirement> {
    Ok(Requirement {
        id: row.get("id")?,
        project_id: row.get("project_id")?,
        key: row.get("key")?,
        title: row.get("title")?,
        body: row.get("body")?,
        status: row.get("status")?,
        feature_id: row.get("feature_id")?,
        source_ref: row.get("source_ref")?,
        content_hash: row.get("content_hash")?,
        created_at: timestamp(row, "created_at")?,
    })
}

fn next_sequence(
    tx: &Transaction<'_>,
    project_id: i64,
    column: &str,
) -> StoreResult<(String, i64)> {
    let (key, sequence): (String, i64) = tx.query_row(
        &format!("SELECT key, {column} FROM projects WHERE id = ?1"),
        [project_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    tx.execute(
        &format!("UPDATE projects SET {column} = {column} + 1 WHERE id = ?1"),
        [project_id],
    )?;
    Ok((key, sequence))
}

fn record_history(
    tx: &Transaction<'_>,
    task_id: i64,
    from: Option<TaskStatus>,
    to: TaskStatus,
    reason: Option<&str>,
    actor: &str,
    run_id: Option<&str>,
) -> StoreResult<()> {
    tx.execute(
        "INSERT INTO task_history (task_id, from_status, to_status, reason, actor, run_id, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![task_id, from.map(|s| s.as_str()), to.as_str(), reason, actor, run_id, now_text()],
    )?;
    Ok(())
}

fn load_task(tx: &Transaction<'_>, id: i64) -> StoreResult<Task> {
    tx.query_row("SELECT * FROM tasks WHERE id = ?1", [id], task_from_row)
        .optional()?
        .ok_or_else(|| StoreError::NotFound(format!("task #{id}")))
}

impl Store {
    pub fn create_task(&mut self, project_id: i64, task: &NewTask) -> StoreResult<Task> {
        if task.title.trim().is_empty() {
            return Err(DomainError::Invalid("task title cannot be empty".into()).into());
        }
        let id = self.write(|tx| {
            let (project_key, sequence) = next_sequence(tx, project_id, "next_task_seq")?;
            let now = now_text();
            let completed_at = (task.status == TaskStatus::Completed).then(|| now.clone());
            let completion = (task.status == TaskStatus::Completed).then_some(CompletionSource::Imported.as_str());
            tx.execute(
                "INSERT INTO tasks (project_id, key, title, description, kind, priority, status, feature_id, milestone_id, parent_id, labels, acceptance_criteria, source_refs, source_hash, max_attempts, position, created_at, updated_at, completed_at, completion_source)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?17, ?18, ?19)",
                params![
                    project_id,
                    format!("{project_key}-{sequence}"),
                    task.title.trim(),
                    task.description,
                    task.kind.as_str(),
                    task.priority.as_str(),
                    task.status.as_str(),
                    task.feature_id,
                    task.milestone_id,
                    task.parent_id,
                    to_json(&task.labels),
                    to_json(&task.acceptance_criteria),
                    to_json(&task.source_refs),
                    task.source_hash,
                    task.max_attempts.max(1),
                    sequence,
                    now,
                    completed_at,
                    completion
                ],
            )?;
            let id = tx.last_insert_rowid();
            record_history(tx, id, None, task.status, Some("created"), "user", None)?;
            Ok(id)
        })?;
        self.task(id)
    }

    pub fn task(&self, id: i64) -> StoreResult<Task> {
        self.conn()
            .query_row("SELECT * FROM tasks WHERE id = ?1", [id], task_from_row)
            .optional()?
            .ok_or_else(|| StoreError::NotFound(format!("task #{id}")))
    }

    pub fn task_by_key(&self, project_id: i64, key: &str) -> StoreResult<Task> {
        let normalized = key.trim().to_ascii_uppercase();
        let found = self
            .conn()
            .query_row(
                "SELECT * FROM tasks WHERE project_id = ?1 AND (key = ?2 OR CAST(position AS TEXT) = ?2)",
                params![project_id, normalized],
                task_from_row,
            )
            .optional()?;
        found.ok_or_else(|| StoreError::NotFound(format!("no task '{key}' in this project")))
    }

    pub fn task_by_source_hash(&self, project_id: i64, hash: &str) -> StoreResult<Option<Task>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT * FROM tasks WHERE project_id = ?1 AND source_hash = ?2 LIMIT 1",
                params![project_id, hash],
                task_from_row,
            )
            .optional()?)
    }

    pub fn list_tasks(&self, project_id: i64, filter: &TaskFilter) -> StoreResult<Vec<Task>> {
        let mut statement = self
            .conn()
            .prepare("SELECT * FROM tasks WHERE project_id = ?1 ORDER BY position, id")?;
        let rows = statement.query_map([project_id], task_from_row)?;
        let tasks: Vec<Task> = rows.collect::<Result<_, _>>()?;
        Ok(tasks
            .into_iter()
            .filter(|task| filter.statuses.is_empty() || filter.statuses.contains(&task.status))
            .filter(|task| {
                filter
                    .label
                    .as_ref()
                    .is_none_or(|label| task.labels.iter().any(|l| l.eq_ignore_ascii_case(label)))
            })
            .filter(|task| {
                filter
                    .milestone_id
                    .is_none_or(|m| task.milestone_id == Some(m))
            })
            .filter(|task| filter.feature_id.is_none_or(|f| task.feature_id == Some(f)))
            .filter(|task| {
                filter.keys.is_empty()
                    || filter
                        .keys
                        .iter()
                        .any(|key| key.eq_ignore_ascii_case(&task.key))
            })
            .collect())
    }

    pub fn update_task(&mut self, id: i64, patch: &TaskPatch) -> StoreResult<Task> {
        self.write(|tx| {
            let current = load_task(tx, id)?;
            let title = patch.title.clone().unwrap_or(current.title);
            if title.trim().is_empty() {
                return Err(DomainError::Invalid("task title cannot be empty".into()).into());
            }
            tx.execute(
                "UPDATE tasks SET title = ?2, description = ?3, kind = ?4, priority = ?5, labels = ?6, acceptance_criteria = ?7, feature_id = ?8, milestone_id = ?9, max_attempts = ?10, updated_at = ?11 WHERE id = ?1",
                params![
                    id,
                    title.trim(),
                    patch.description.clone().or(current.description),
                    patch.kind.unwrap_or(current.kind).as_str(),
                    patch.priority.unwrap_or(current.priority).as_str(),
                    to_json(patch.labels.as_ref().unwrap_or(&current.labels)),
                    to_json(patch.acceptance_criteria.as_ref().unwrap_or(&current.acceptance_criteria)),
                    patch.feature_id.unwrap_or(current.feature_id),
                    patch.milestone_id.unwrap_or(current.milestone_id),
                    patch.max_attempts.unwrap_or(current.max_attempts).max(1),
                    now_text()
                ],
            )?;
            Ok(())
        })?;
        self.task(id)
    }

    pub fn transition_task(
        &mut self,
        id: i64,
        to: TaskStatus,
        reason: Option<&str>,
        actor: &str,
        run_id: Option<&str>,
        completion: Option<CompletionSource>,
    ) -> StoreResult<Task> {
        self.write(|tx| {
            let task = load_task(tx, id)?;
            task.status.transition(to)?;
            let now = now_text();
            let completed_at = (to == TaskStatus::Completed).then(|| now.clone());
            let blocked_reason = matches!(to, TaskStatus::Blocked | TaskStatus::Failed | TaskStatus::Waiting)
                .then(|| reason.map(str::to_string))
                .flatten();
            let clear_lease = !to.is_active();
            tx.execute(
                "UPDATE tasks SET status = ?2, updated_at = ?3, completed_at = ?4, completion_source = ?5, blocked_reason = ?6,
                    blocker_kind = CASE WHEN ?2 = 'blocked' THEN blocker_kind ELSE NULL END,
                    lease_owner = CASE WHEN ?7 THEN NULL ELSE lease_owner END,
                    lease_expires_at = CASE WHEN ?7 THEN NULL ELSE lease_expires_at END,
                    not_before = CASE WHEN ?2 = 'pending' THEN NULL ELSE not_before END,
                    attempts = CASE WHEN ?2 = 'pending' AND ?8 IN ('failed', 'cancelled', 'completed') THEN 0 ELSE attempts END,
                    continuations = CASE WHEN ?2 = 'pending' AND ?8 IN ('failed', 'cancelled', 'completed') THEN 0 ELSE continuations END
                 WHERE id = ?1",
                params![
                    id,
                    to.as_str(),
                    now,
                    completed_at,
                    completion.filter(|_| to == TaskStatus::Completed).map(|c| c.as_str()),
                    blocked_reason,
                    clear_lease,
                    task.status.as_str()
                ],
            )?;
            record_history(tx, id, Some(task.status), to, reason, actor, run_id)?;
            Ok(())
        })?;
        self.task(id)
    }

    pub fn set_blocker_kind(&mut self, id: i64, kind: Option<BlockerKind>) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE tasks SET blocker_kind = ?2 WHERE id = ?1",
            params![id, kind.map(|kind| kind.as_str())],
        )?;
        Ok(())
    }

    pub fn acquire_lease(
        &mut self,
        id: i64,
        owner: &str,
        expires_at: DateTime<Utc>,
        run_id: Option<&str>,
    ) -> StoreResult<bool> {
        self.write(|tx| {
            let now = now_text();
            let updated = tx.execute(
                "UPDATE tasks SET status = 'running', lease_owner = ?2, lease_expires_at = ?3, updated_at = ?4
                 WHERE id = ?1 AND status IN ('pending', 'retrying')
                   AND (lease_expires_at IS NULL OR lease_expires_at < ?4)",
                params![id, owner, format_timestamp(expires_at), now],
            )?;
            if updated == 1 {
                let previous: Option<String> = tx
                    .query_row(
                        "SELECT to_status FROM task_history WHERE task_id = ?1 ORDER BY id DESC LIMIT 1",
                        [id],
                        |row| row.get(0),
                    )
                    .optional()?;
                let from = previous.and_then(|status| status.parse::<TaskStatus>().ok());
                record_history(tx, id, from, TaskStatus::Running, Some("lease acquired"), owner, run_id)?;
            }
            Ok(updated == 1)
        })
    }

    pub fn renew_lease(
        &mut self,
        id: i64,
        owner: &str,
        expires_at: DateTime<Utc>,
    ) -> StoreResult<bool> {
        let updated = self.conn().execute(
            "UPDATE tasks SET lease_expires_at = ?3 WHERE id = ?1 AND lease_owner = ?2",
            params![id, owner, format_timestamp(expires_at)],
        )?;
        Ok(updated == 1)
    }

    pub fn set_task_status_field(&mut self, id: i64, status: TaskStatus) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE tasks SET status = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, status.as_str(), now_text()],
        )?;
        Ok(())
    }

    pub fn record_failed_attempt(
        &mut self,
        id: i64,
        not_before: Option<DateTime<Utc>>,
    ) -> StoreResult<Task> {
        self.conn().execute(
            "UPDATE tasks SET attempts = attempts + 1, not_before = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, not_before.map(format_timestamp), now_text()],
        )?;
        self.task(id)
    }

    pub fn record_continuation(&mut self, id: i64) -> StoreResult<Task> {
        self.conn().execute(
            "UPDATE tasks SET continuations = continuations + 1, not_before = NULL, updated_at = ?2 WHERE id = ?1",
            params![id, now_text()],
        )?;
        self.task(id)
    }

    pub fn reclaim_expired_leases(
        &mut self,
        project_id: Option<i64>,
        now: DateTime<Utc>,
    ) -> StoreResult<Vec<Task>> {
        let expired: Vec<i64> = {
            let mut statement = self.conn().prepare(
                "SELECT id FROM tasks WHERE status IN ('running', 'verifying') AND (?1 IS NULL OR project_id = ?1)
                 AND (lease_expires_at IS NULL OR lease_expires_at < ?2)",
            )?;
            let rows = statement
                .query_map(params![project_id, format_timestamp(now)], |row| row.get(0))?;
            rows.collect::<Result<_, _>>()?
        };
        let mut reclaimed = Vec::with_capacity(expired.len());
        for id in expired {
            reclaimed.push(self.transition_task(
                id,
                TaskStatus::Pending,
                Some("lease expired; execution was interrupted"),
                "recovery",
                None,
                None,
            )?);
        }
        Ok(reclaimed)
    }

    pub fn release_leases_owned_by(&mut self, owner: &str) -> StoreResult<Vec<Task>> {
        let owned: Vec<i64> = {
            let mut statement = self
                .conn()
                .prepare("SELECT id FROM tasks WHERE lease_owner = ?1 AND status IN ('running', 'verifying')")?;
            let rows = statement.query_map([owner], |row| row.get(0))?;
            rows.collect::<Result<_, _>>()?
        };
        let mut released = Vec::new();
        for id in owned {
            released.push(self.transition_task(
                id,
                TaskStatus::Pending,
                Some("run released its lease"),
                "recovery",
                None,
                None,
            )?);
        }
        Ok(released)
    }

    pub fn task_history(&self, task_id: i64) -> StoreResult<Vec<TaskHistoryEntry>> {
        let mut statement = self
            .conn()
            .prepare("SELECT * FROM task_history WHERE task_id = ?1 ORDER BY id")?;
        let rows = statement.query_map([task_id], |row| {
            Ok(TaskHistoryEntry {
                from_status: optional_enumeration(row, "from_status")?,
                to_status: enumeration(row, "to_status")?,
                reason: row.get("reason")?,
                actor: row.get("actor")?,
                run_id: row.get("run_id")?,
                created_at: timestamp(row, "created_at")?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn dependencies(&self, project_id: i64) -> StoreResult<Vec<(i64, i64)>> {
        let mut statement = self.conn().prepare(
            "SELECT d.task_id, d.depends_on_id FROM task_dependencies d JOIN tasks t ON t.id = d.task_id WHERE t.project_id = ?1",
        )?;
        let rows = statement.query_map([project_id], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn task_graph(&self, project_id: i64) -> StoreResult<TaskGraph> {
        let tasks = self.list_tasks(project_id, &TaskFilter::default())?;
        Ok(TaskGraph::new(
            tasks.iter().map(|task| task.id),
            self.dependencies(project_id)?,
        ))
    }

    pub fn add_dependency(&mut self, task_id: i64, depends_on_id: i64) -> StoreResult<()> {
        let task = self.task(task_id)?;
        let dependency = self.task(depends_on_id)?;
        if task.project_id != dependency.project_id {
            return Err(
                DomainError::Invalid("dependencies must stay within one project".into()).into(),
            );
        }
        let graph = self.task_graph(task.project_id)?;
        if let Err(error) = graph.validate_edge(task_id, depends_on_id) {
            return Err(match error {
                DomainError::DependencyCycle { path } => {
                    let keys = path
                        .iter()
                        .map(|id| {
                            id.parse::<i64>()
                                .ok()
                                .and_then(|id| self.task(id).ok())
                                .map(|task| task.key)
                                .unwrap_or_else(|| id.clone())
                        })
                        .collect();
                    DomainError::DependencyCycle { path: keys }.into()
                }
                other => other.into(),
            });
        }
        self.conn().execute(
            "INSERT OR IGNORE INTO task_dependencies (task_id, depends_on_id) VALUES (?1, ?2)",
            params![task_id, depends_on_id],
        )?;
        Ok(())
    }

    pub fn remove_dependency(&mut self, task_id: i64, depends_on_id: i64) -> StoreResult<bool> {
        Ok(self.conn().execute(
            "DELETE FROM task_dependencies WHERE task_id = ?1 AND depends_on_id = ?2",
            params![task_id, depends_on_id],
        )? == 1)
    }

    pub fn create_milestone(
        &mut self,
        project_id: i64,
        milestone: &NewMilestone,
    ) -> StoreResult<Milestone> {
        let id = self.write(|tx| {
            let (_, sequence) = next_sequence(tx, project_id, "next_milestone_seq")?;
            let key = milestone
                .key
                .clone()
                .unwrap_or_else(|| format!("M{sequence}"))
                .to_ascii_uppercase();
            let taken: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM milestones WHERE project_id = ?1 AND key = ?2)",
                params![project_id, key],
                |row| row.get(0),
            )?;
            if taken {
                return Err(StoreError::Conflict(format!(
                    "milestone {key} already exists in this project"
                )));
            }
            tx.execute(
                "INSERT INTO milestones (project_id, key, title, description, position, source_ref, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![project_id, key, milestone.title, milestone.description, sequence, milestone.source_ref, now_text()],
            )?;
            Ok(tx.last_insert_rowid())
        })?;
        Ok(self.conn().query_row(
            "SELECT * FROM milestones WHERE id = ?1",
            [id],
            milestone_from_row,
        )?)
    }

    /// Changes a milestone's title or description; an empty description removes it.
    pub fn update_milestone(
        &mut self,
        id: i64,
        title: Option<&str>,
        description: Option<&str>,
    ) -> StoreResult<Milestone> {
        if title.is_some_and(|t| t.trim().is_empty()) {
            return Err(StoreError::Conflict("a milestone needs a title".into()));
        }
        self.conn().execute(
            "UPDATE milestones SET title = COALESCE(?2, title), description = CASE WHEN ?3 IS NULL THEN description WHEN ?3 = '' THEN NULL ELSE ?3 END WHERE id = ?1",
            params![id, title.map(str::trim), description.map(str::trim)],
        )?;
        Ok(self.conn().query_row(
            "SELECT * FROM milestones WHERE id = ?1",
            [id],
            milestone_from_row,
        )?)
    }

    pub fn list_milestones(&self, project_id: i64) -> StoreResult<Vec<Milestone>> {
        let mut statement = self
            .conn()
            .prepare("SELECT * FROM milestones WHERE project_id = ?1 ORDER BY position")?;
        let rows = statement.query_map([project_id], milestone_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn milestone_by_key(&self, project_id: i64, key: &str) -> StoreResult<Milestone> {
        self.conn()
            .query_row(
                "SELECT * FROM milestones WHERE project_id = ?1 AND key = upper(?2)",
                params![project_id, key],
                milestone_from_row,
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound(format!("no milestone '{key}' in this project")))
    }

    pub fn milestone_by_source(
        &self,
        project_id: i64,
        source_ref: &str,
    ) -> StoreResult<Option<Milestone>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT * FROM milestones WHERE project_id = ?1 AND source_ref = ?2",
                params![project_id, source_ref],
                milestone_from_row,
            )
            .optional()?)
    }

    pub fn create_feature(
        &mut self,
        project_id: i64,
        feature: &NewFeature,
    ) -> StoreResult<Feature> {
        if feature.maturity.requires_verification_evidence() {
            return Err(DomainError::Invalid(format!(
                "a new feature cannot start as '{}'; record verification evidence first",
                feature.maturity
            ))
            .into());
        }
        let id = self.write(|tx| {
            let (project_key, sequence) = next_sequence(tx, project_id, "next_feature_seq")?;
            let now = now_text();
            tx.execute(
                "INSERT INTO features (project_id, key, title, description, maturity, milestone_id, source_ref, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
                params![project_id, format!("{project_key}-F{sequence}"), feature.title, feature.description, feature.maturity.as_str(), feature.milestone_id, feature.source_ref, now],
            )?;
            Ok(tx.last_insert_rowid())
        })?;
        self.feature(id)
    }

    pub fn feature(&self, id: i64) -> StoreResult<Feature> {
        self.conn()
            .query_row(
                "SELECT * FROM features WHERE id = ?1",
                [id],
                feature_from_row,
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound(format!("feature #{id}")))
    }

    pub fn feature_by_key(&self, project_id: i64, key: &str) -> StoreResult<Feature> {
        self.conn()
            .query_row(
                "SELECT * FROM features WHERE project_id = ?1 AND key = upper(?2)",
                params![project_id, key],
                feature_from_row,
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound(format!("no feature '{key}' in this project")))
    }

    pub fn feature_by_source(
        &self,
        project_id: i64,
        source_ref: &str,
    ) -> StoreResult<Option<Feature>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT * FROM features WHERE project_id = ?1 AND source_ref = ?2",
                params![project_id, source_ref],
                feature_from_row,
            )
            .optional()?)
    }

    pub fn list_features(&self, project_id: i64) -> StoreResult<Vec<Feature>> {
        let mut statement = self
            .conn()
            .prepare("SELECT * FROM features WHERE project_id = ?1 ORDER BY id")?;
        let rows = statement.query_map([project_id], feature_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn set_feature_maturity(
        &mut self,
        feature_id: i64,
        maturity: FeatureMaturity,
        kind: EvidenceKind,
        detail: &str,
        verification_id: Option<i64>,
    ) -> StoreResult<Feature> {
        if maturity.requires_verification_evidence() {
            let passed: bool = match verification_id {
                Some(id) => self.conn().query_row(
                    "SELECT EXISTS(SELECT 1 FROM verifications WHERE id = ?1 AND passed = 1)",
                    [id],
                    |row| row.get(0),
                )?,
                None => false,
            };
            if !passed || kind != EvidenceKind::Verification {
                return Err(DomainError::Invalid(format!(
                    "'{maturity}' requires a passing verification record as evidence"
                ))
                .into());
            }
        }
        if kind == EvidenceKind::AgentClaim && maturity.is_done() {
            return Err(DomainError::Invalid(
                "an agent claim alone cannot mark a feature as functional or verified".into(),
            )
            .into());
        }
        self.write(|tx| {
            let now = now_text();
            tx.execute(
                "UPDATE features SET maturity = ?2, updated_at = ?3 WHERE id = ?1",
                params![feature_id, maturity.as_str(), now],
            )?;
            tx.execute(
                "INSERT INTO feature_evidence (feature_id, maturity, kind, detail, verification_id, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![feature_id, maturity.as_str(), kind.as_str(), detail, verification_id, now],
            )?;
            Ok(())
        })?;
        self.feature(feature_id)
    }

    pub fn feature_evidence(&self, feature_id: i64) -> StoreResult<Vec<FeatureEvidence>> {
        let mut statement = self
            .conn()
            .prepare("SELECT * FROM feature_evidence WHERE feature_id = ?1 ORDER BY id")?;
        let rows = statement.query_map([feature_id], |row| {
            Ok(FeatureEvidence {
                id: row.get("id")?,
                feature_id: row.get("feature_id")?,
                maturity: enumeration(row, "maturity")?,
                kind: enumeration(row, "kind")?,
                detail: row.get("detail")?,
                verification_id: row.get("verification_id")?,
                created_at: timestamp(row, "created_at")?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn create_requirement(
        &mut self,
        project_id: i64,
        requirement: &NewRequirement,
    ) -> StoreResult<Requirement> {
        let id = self.write(|tx| {
            let (project_key, sequence) = next_sequence(tx, project_id, "next_requirement_seq")?;
            tx.execute(
                "INSERT INTO requirements (project_id, key, title, body, feature_id, source_ref, content_hash, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![project_id, format!("{project_key}-R{sequence}"), requirement.title, requirement.body, requirement.feature_id, requirement.source_ref, requirement.content_hash, now_text()],
            )?;
            Ok(tx.last_insert_rowid())
        })?;
        Ok(self.conn().query_row(
            "SELECT * FROM requirements WHERE id = ?1",
            [id],
            requirement_from_row,
        )?)
    }

    pub fn requirement_by_hash(
        &self,
        project_id: i64,
        hash: &str,
    ) -> StoreResult<Option<Requirement>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT * FROM requirements WHERE project_id = ?1 AND content_hash = ?2",
                params![project_id, hash],
                requirement_from_row,
            )
            .optional()?)
    }

    pub fn list_requirements(&self, project_id: i64) -> StoreResult<Vec<Requirement>> {
        let mut statement = self
            .conn()
            .prepare("SELECT * FROM requirements WHERE project_id = ?1 ORDER BY id")?;
        let rows = statement.query_map([project_id], requirement_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn set_requirement_status(&mut self, id: i64, status: &str) -> StoreResult<()> {
        if !matches!(status, "proposed" | "accepted" | "rejected" | "implemented") {
            return Err(
                DomainError::Invalid(format!("unknown requirement status '{status}'")).into(),
            );
        }
        self.conn().execute(
            "UPDATE requirements SET status = ?2 WHERE id = ?1",
            params![id, status],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NewProject;
    use chrono::Duration;

    fn setup() -> (Store, i64) {
        let mut store = Store::open_in_memory().expect("store");
        let project = store
            .insert_project(&NewProject {
                name: "Demo".into(),
                root_path: "/demo".into(),
                ..NewProject::default()
            })
            .expect("project");
        (store, project.id)
    }

    #[test]
    fn milestones_can_be_renamed_and_keep_unique_keys() {
        let (mut store, project) = setup();
        let new = |key: Option<&str>| NewMilestone {
            title: "Pricing".into(),
            description: Some("First pass".into()),
            key: key.map(str::to_string),
            source_ref: None,
        };
        let first = store
            .create_milestone(project, &new(Some("p1")))
            .expect("first");
        assert_eq!(first.key, "P1");
        assert!(matches!(
            store.create_milestone(project, &new(Some("P1"))),
            Err(StoreError::Conflict(_))
        ));
        let renamed = store
            .update_milestone(first.id, Some(" Pricing and tax "), None)
            .expect("rename");
        assert_eq!(renamed.title, "Pricing and tax");
        assert_eq!(renamed.description.as_deref(), Some("First pass"));
        let cleared = store
            .update_milestone(first.id, None, Some(""))
            .expect("clear");
        assert_eq!(cleared.description, None);
        assert!(store.update_milestone(first.id, Some("  "), None).is_err());
    }

    #[test]
    fn change_fingerprint_covers_mutations_without_events() {
        let (mut store, project) = setup();
        let mut seen = vec![store.change_fingerprint().expect("fingerprint")];
        let mut changed = |store: &Store, what: &str| {
            let next = store.change_fingerprint().expect("fingerprint");
            assert!(
                !seen.contains(&next),
                "{what} did not change the fingerprint"
            );
            seen.push(next);
        };
        let first = store
            .create_task(project, &NewTask::titled("One"))
            .expect("one");
        changed(&store, "create");
        let second = store
            .create_task(project, &NewTask::titled("Two"))
            .expect("two");
        store.add_dependency(second.id, first.id).expect("dep");
        changed(&store, "add dependency");
        store
            .remove_dependency(second.id, first.id)
            .expect("remove");
        changed(&store, "remove dependency");
        store
            .transition_task(first.id, TaskStatus::Cancelled, None, "user", None, None)
            .expect("cancel");
        changed(&store, "cancel");
        store
            .transition_task(first.id, TaskStatus::Pending, None, "user", None, None)
            .expect("reopen");
        changed(&store, "reopen");
        assert_eq!(store.latest_event_id().expect("events"), 0);
    }

    #[test]
    fn assigns_sequential_keys_and_records_history() {
        let (mut store, project) = setup();
        let first = store
            .create_task(project, &NewTask::titled("One"))
            .expect("one");
        let second = store
            .create_task(project, &NewTask::titled("Two"))
            .expect("two");
        assert_eq!(first.key, "DEM-1");
        assert_eq!(second.key, "DEM-2");
        assert_eq!(
            store.task_by_key(project, "dem-2").expect("lookup").id,
            second.id
        );
        assert_eq!(store.task_history(first.id).expect("history").len(), 1);
    }

    #[test]
    fn rejects_dependency_cycles_with_readable_path() {
        let (mut store, project) = setup();
        let a = store
            .create_task(project, &NewTask::titled("A"))
            .expect("a");
        let b = store
            .create_task(project, &NewTask::titled("B"))
            .expect("b");
        store.add_dependency(b.id, a.id).expect("b needs a");
        let error = store.add_dependency(a.id, b.id).expect_err("cycle");
        assert!(error.to_string().contains("DEM-1"));
    }

    #[test]
    fn only_one_owner_can_lease_a_task() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("db.sqlite");
        let mut first = Store::open(&path).expect("first");
        let project = first
            .insert_project(&NewProject {
                name: "Race".into(),
                root_path: "/race".into(),
                ..NewProject::default()
            })
            .expect("project");
        let task = first
            .create_task(project.id, &NewTask::titled("Contended"))
            .expect("task");
        let mut second = Store::open(&path).expect("second");
        let expiry = Utc::now() + Duration::minutes(5);
        assert!(
            first
                .acquire_lease(task.id, "run-a", expiry, None)
                .expect("lease a")
        );
        assert!(
            !second
                .acquire_lease(task.id, "run-b", expiry, None)
                .expect("lease b")
        );
        assert_eq!(
            second.task(task.id).expect("task").lease_owner.as_deref(),
            Some("run-a")
        );
    }

    #[test]
    fn reclaims_expired_leases_after_a_crash() {
        let (mut store, project) = setup();
        let task = store
            .create_task(project, &NewTask::titled("Interrupted"))
            .expect("task");
        let past = Utc::now() - Duration::minutes(1);
        assert!(
            store
                .acquire_lease(task.id, "dead-run", past, None)
                .expect("lease")
        );
        let reclaimed = store
            .reclaim_expired_leases(Some(project), Utc::now())
            .expect("reclaim");
        assert_eq!(reclaimed.len(), 1);
        let task = store.task(task.id).expect("task");
        assert_eq!(task.status, TaskStatus::Pending);
        assert!(task.lease_owner.is_none());
    }

    #[test]
    fn verified_maturity_requires_passing_verification() {
        let (mut store, project) = setup();
        let feature = store
            .create_feature(
                project,
                &NewFeature {
                    title: "Login".into(),
                    description: None,
                    maturity: FeatureMaturity::Planned,
                    milestone_id: None,
                    source_ref: None,
                },
            )
            .expect("feature");
        assert!(
            store
                .set_feature_maturity(
                    feature.id,
                    FeatureMaturity::Verified,
                    EvidenceKind::AgentClaim,
                    "agent says so",
                    None
                )
                .is_err()
        );
        assert!(
            store
                .set_feature_maturity(
                    feature.id,
                    FeatureMaturity::Functional,
                    EvidenceKind::AgentClaim,
                    "agent says so",
                    None
                )
                .is_err()
        );
        let updated = store
            .set_feature_maturity(
                feature.id,
                FeatureMaturity::ImplementedInSource,
                EvidenceKind::Source,
                "src/login.rs",
                None,
            )
            .expect("source evidence");
        assert_eq!(updated.maturity, FeatureMaturity::ImplementedInSource);
        assert_eq!(
            store.feature_evidence(feature.id).expect("evidence").len(),
            1
        );
    }
}

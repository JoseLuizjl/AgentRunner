use agent_runner_core::{
    Checkpoint, Event, ExecutionMode, ExitReason, Run, RunBudget, RunScope, RunStatus, Session,
    SessionOrigin, SessionStatus, Usage, UsageSource, Verification,
};
use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, Row, params};
use serde::Serialize;

use crate::rows::{
    enumeration, format_timestamp, json, now_text, optional_enumeration, optional_timestamp,
    timestamp, to_json,
};
use crate::{Store, StoreError, StoreResult};

#[derive(Debug, Clone)]
pub struct NewRun {
    pub project_id: i64,
    pub provider: String,
    pub workflow: String,
    pub mode: ExecutionMode,
    pub scope: RunScope,
    pub budget: RunBudget,
    pub allow_provider_fallback: bool,
    pub status: RunStatus,
}

#[derive(Debug, Clone)]
pub struct NewSession {
    pub project_id: i64,
    pub run_id: Option<String>,
    pub task_id: Option<i64>,
    pub provider: String,
    pub model: Option<String>,
    pub origin: SessionOrigin,
    pub objective: Option<String>,
    pub attempt: u32,
    pub log_path: Option<String>,
    pub native_session_id: Option<String>,
    pub start_tree: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct SessionOutcome {
    pub status: Option<SessionStatus>,
    pub exit_reason: Option<String>,
    pub native_session_id: Option<String>,
    pub model: Option<String>,
    pub usage: Usage,
    pub files_changed: Vec<String>,
    pub summary: Option<String>,
    pub end_tree: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct NewEvent {
    pub project_id: Option<i64>,
    pub run_id: Option<String>,
    pub session_id: Option<String>,
    pub task_id: Option<i64>,
    pub kind: String,
    pub message: String,
    pub payload: serde_json::Value,
}

#[derive(Debug, Clone)]
pub struct NewVerification {
    pub project_id: i64,
    pub task_id: Option<i64>,
    pub run_id: Option<String>,
    pub session_id: Option<String>,
    pub gate: String,
    pub command: String,
    pub exit_code: Option<i32>,
    pub passed: bool,
    pub output_excerpt: String,
    pub duration_ms: u64,
    pub revision: Option<String>,
    pub environment: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProviderState {
    pub provider: String,
    pub status: String,
    pub reason: Option<String>,
    pub resume_at: Option<DateTime<Utc>>,
    pub consecutive_failures: u32,
    pub updated_at: DateTime<Utc>,
}

fn run_from_row(row: &Row<'_>) -> rusqlite::Result<Run> {
    Ok(Run {
        id: row.get("id")?,
        project_id: row.get("project_id")?,
        provider: row.get("provider")?,
        status: enumeration(row, "status")?,
        workflow: row.get("workflow")?,
        mode: enumeration(row, "mode")?,
        scope: json::<RunScope>(row, "scope")?,
        budget: json::<RunBudget>(row, "budget")?,
        allow_provider_fallback: row.get("allow_provider_fallback")?,
        iterations: row.get("iterations")?,
        tasks_completed: row.get("tasks_completed")?,
        consecutive_no_progress: row.get("consecutive_no_progress")?,
        auto_resumes: row.get("auto_resumes")?,
        owner_pid: row.get("owner_pid")?,
        heartbeat_at: optional_timestamp(row, "heartbeat_at")?,
        resume_at: optional_timestamp(row, "resume_at")?,
        wait_reason: row.get("wait_reason")?,
        stop_requested: row.get("stop_requested")?,
        pause_requested: row.get("pause_requested")?,
        exit_reason: optional_enumeration::<ExitReason>(row, "exit_reason")?,
        created_at: timestamp(row, "created_at")?,
        started_at: optional_timestamp(row, "started_at")?,
        ended_at: optional_timestamp(row, "ended_at")?,
    })
}

fn session_from_row(row: &Row<'_>) -> rusqlite::Result<Session> {
    let tokens = |column: &str| -> rusqlite::Result<Option<u64>> {
        Ok(row
            .get::<_, Option<i64>>(column)?
            .map(|value| value.max(0) as u64))
    };
    Ok(Session {
        id: row.get("id")?,
        project_id: row.get("project_id")?,
        run_id: row.get("run_id")?,
        task_id: row.get("task_id")?,
        provider: row.get("provider")?,
        model: row.get("model")?,
        native_session_id: row.get("native_session_id")?,
        origin: enumeration(row, "origin")?,
        objective: row.get("objective")?,
        status: enumeration(row, "status")?,
        exit_reason: row.get("exit_reason")?,
        attempt: row.get("attempt")?,
        started_at: timestamp(row, "started_at")?,
        ended_at: optional_timestamp(row, "ended_at")?,
        usage: Usage {
            input_tokens: tokens("input_tokens")?,
            output_tokens: tokens("output_tokens")?,
            cache_read_tokens: tokens("cache_read_tokens")?,
            cache_write_tokens: tokens("cache_write_tokens")?,
            cost_usd: row.get("cost_usd")?,
            source: enumeration::<UsageSource>(row, "usage_source")?,
        },
        log_path: row.get("log_path")?,
        files_changed: json(row, "files_changed")?,
        summary: row.get("summary")?,
        start_tree: row.get("start_tree")?,
        end_tree: row.get("end_tree")?,
    })
}

fn event_from_row(row: &Row<'_>) -> rusqlite::Result<Event> {
    Ok(Event {
        id: row.get("id")?,
        project_id: row.get("project_id")?,
        run_id: row.get("run_id")?,
        session_id: row.get("session_id")?,
        task_id: row.get("task_id")?,
        kind: row.get("kind")?,
        message: row.get("message")?,
        payload: json(row, "payload")?,
        created_at: timestamp(row, "created_at")?,
    })
}

fn verification_from_row(row: &Row<'_>) -> rusqlite::Result<Verification> {
    Ok(Verification {
        id: row.get("id")?,
        project_id: row.get("project_id")?,
        task_id: row.get("task_id")?,
        run_id: row.get("run_id")?,
        session_id: row.get("session_id")?,
        gate: row.get("gate")?,
        command: row.get("command")?,
        exit_code: row.get("exit_code")?,
        passed: row.get("passed")?,
        output_excerpt: row.get("output_excerpt")?,
        duration_ms: row.get::<_, i64>("duration_ms")?.max(0) as u64,
        revision: row.get("revision")?,
        environment: row.get("environment")?,
        created_at: timestamp(row, "created_at")?,
    })
}

fn checkpoint_from_row(row: &Row<'_>) -> rusqlite::Result<Checkpoint> {
    Ok(Checkpoint {
        id: row.get("id")?,
        project_id: row.get("project_id")?,
        run_id: row.get("run_id")?,
        task_id: row.get("task_id")?,
        session_id: row.get("session_id")?,
        summary: row.get("summary")?,
        git_head: row.get("git_head")?,
        git_dirty: row.get("git_dirty")?,
        data: json(row, "data")?,
        created_at: timestamp(row, "created_at")?,
    })
}

impl Store {
    pub fn create_run(&mut self, run: &NewRun) -> StoreResult<Run> {
        let id = uuid::Uuid::new_v4().to_string();
        self.conn().execute(
            "INSERT INTO runs (id, project_id, provider, status, workflow, mode, scope, budget, allow_provider_fallback, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![id, run.project_id, run.provider, run.status.as_str(), run.workflow, run.mode.as_str(), to_json(&run.scope), to_json(&run.budget), run.allow_provider_fallback, now_text()],
        )?;
        self.run(&id)
    }

    pub fn run(&self, id: &str) -> StoreResult<Run> {
        let found = self
            .conn()
            .query_row(
                "SELECT * FROM runs WHERE id = ?1 OR id LIKE ?1 || '%' ORDER BY id = ?1 DESC LIMIT 1",
                [id],
                run_from_row,
            )
            .optional()?;
        found.ok_or_else(|| StoreError::NotFound(format!("no run matches '{id}'")))
    }

    pub fn list_runs(
        &self,
        project_id: Option<i64>,
        statuses: &[RunStatus],
        limit: usize,
    ) -> StoreResult<Vec<Run>> {
        let mut statement = self.conn().prepare(
            "SELECT * FROM runs WHERE (?1 IS NULL OR project_id = ?1) ORDER BY created_at DESC",
        )?;
        let rows = statement.query_map([project_id], run_from_row)?;
        let runs: Vec<Run> = rows.collect::<Result<_, _>>()?;
        Ok(runs
            .into_iter()
            .filter(|run| statuses.is_empty() || statuses.contains(&run.status))
            .take(limit)
            .collect())
    }

    pub fn claim_run(
        &mut self,
        id: &str,
        pid: u32,
        stale_before: DateTime<Utc>,
    ) -> StoreResult<bool> {
        let now = now_text();
        let updated = self.conn().execute(
            "UPDATE runs SET status = 'running', owner_pid = ?2, heartbeat_at = ?3, started_at = COALESCE(started_at, ?3), resume_at = NULL, wait_reason = NULL, pause_requested = 0, exit_reason = NULL, ended_at = NULL
             WHERE id = ?1 AND stop_requested = 0 AND (status IN ('queued', 'waiting', 'paused', 'interrupted')
                OR (status = 'running' AND (heartbeat_at IS NULL OR heartbeat_at < ?4)))",
            params![id, pid, now, format_timestamp(stale_before)],
        )?;
        Ok(updated == 1)
    }

    pub fn heartbeat_run(&mut self, id: &str) -> StoreResult<Run> {
        self.conn().execute(
            "UPDATE runs SET heartbeat_at = ?2 WHERE id = ?1",
            params![id, now_text()],
        )?;
        self.run(id)
    }

    pub fn record_run_progress(
        &mut self,
        id: &str,
        iterations: u32,
        tasks_completed: u32,
        consecutive_no_progress: u32,
    ) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE runs SET iterations = ?2, tasks_completed = ?3, consecutive_no_progress = ?4, heartbeat_at = ?5 WHERE id = ?1",
            params![id, iterations, tasks_completed, consecutive_no_progress, now_text()],
        )?;
        Ok(())
    }

    pub fn set_run_scope(&mut self, id: &str, scope: &RunScope) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE runs SET scope = ?2 WHERE id = ?1",
            params![id, to_json(scope)],
        )?;
        Ok(())
    }

    pub fn set_run_auto_resumes(&mut self, id: &str, auto_resumes: u32) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE runs SET auto_resumes = ?2 WHERE id = ?1",
            params![id, auto_resumes],
        )?;
        Ok(())
    }

    pub fn finish_run(
        &mut self,
        id: &str,
        status: RunStatus,
        reason: ExitReason,
    ) -> StoreResult<Run> {
        let ended = status.is_finished().then(now_text);
        self.conn().execute(
            "UPDATE runs SET status = ?2, exit_reason = ?3, ended_at = ?4, owner_pid = CASE WHEN ?5 THEN NULL ELSE owner_pid END WHERE id = ?1",
            params![id, status.as_str(), reason.as_str(), ended, status != RunStatus::Running],
        )?;
        self.run(id)
    }

    pub fn set_run_waiting(
        &mut self,
        id: &str,
        resume_at: Option<DateTime<Utc>>,
        reason: &str,
    ) -> StoreResult<Run> {
        self.conn().execute(
            "UPDATE runs SET status = 'waiting', resume_at = ?2, wait_reason = ?3, owner_pid = NULL WHERE id = ?1",
            params![id, resume_at.map(format_timestamp), reason],
        )?;
        self.run(id)
    }

    pub fn set_run_wait_info(
        &mut self,
        id: &str,
        resume_at: Option<DateTime<Utc>>,
        reason: Option<&str>,
    ) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE runs SET resume_at = ?2, wait_reason = ?3 WHERE id = ?1",
            params![id, resume_at.map(format_timestamp), reason],
        )?;
        Ok(())
    }

    pub fn set_run_provider(&mut self, id: &str, provider: &str) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE runs SET provider = ?2 WHERE id = ?1",
            params![id, provider],
        )?;
        Ok(())
    }

    pub fn due_runs(
        &self,
        now: DateTime<Utc>,
        max_auto_resumes: Option<u32>,
    ) -> StoreResult<Vec<Run>> {
        let mut statement = self.conn().prepare(
            "SELECT * FROM runs WHERE stop_requested = 0 AND (status = 'queued'
                OR (status = 'waiting' AND (resume_at IS NULL OR resume_at <= ?1))
                OR (?2 IS NOT NULL AND status = 'interrupted' AND auto_resumes < ?2))
             ORDER BY created_at",
        )?;
        let rows = statement.query_map(
            params![format_timestamp(now), max_auto_resumes],
            run_from_row,
        )?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn request_run_stop(&mut self, id: &str) -> StoreResult<Run> {
        let run = self.run(id)?;
        if run.status.is_finished() {
            return Ok(run);
        }
        let status = if run.status == RunStatus::Running {
            "running"
        } else {
            "stopped"
        };
        self.conn().execute(
            "UPDATE runs SET stop_requested = 1, status = ?2, exit_reason = CASE WHEN ?2 = 'stopped' THEN 'stop_requested' ELSE exit_reason END, ended_at = CASE WHEN ?2 = 'stopped' THEN ?3 ELSE ended_at END WHERE id = ?1",
            params![run.id, status, now_text()],
        )?;
        self.run(&run.id)
    }

    pub fn request_run_pause(&mut self, id: &str) -> StoreResult<Run> {
        let run = self.run(id)?;
        let paused_now = matches!(
            run.status,
            RunStatus::Queued | RunStatus::Waiting | RunStatus::Interrupted
        );
        self.conn().execute(
            "UPDATE runs SET pause_requested = CASE WHEN ?2 THEN 0 ELSE 1 END, status = CASE WHEN ?2 THEN 'paused' ELSE status END WHERE id = ?1 AND status NOT IN ('completed', 'stopped', 'failed')",
            params![run.id, paused_now],
        )?;
        self.run(&run.id)
    }

    pub fn queue_run(&mut self, id: &str) -> StoreResult<Run> {
        let run = self.run(id)?;
        if !run.status.is_resumable() {
            return Err(StoreError::Conflict(format!(
                "run {} is {} and cannot be resumed",
                &run.id[..8],
                run.status
            )));
        }
        self.conn().execute(
            "UPDATE runs SET status = 'queued', pause_requested = 0, resume_at = NULL WHERE id = ?1",
            [&run.id],
        )?;
        self.run(&run.id)
    }

    pub fn mark_stale_runs_interrupted(
        &mut self,
        stale_before: DateTime<Utc>,
    ) -> StoreResult<Vec<Run>> {
        let stale: Vec<String> = {
            let mut statement = self.conn().prepare(
                "SELECT id FROM runs WHERE status = 'running' AND (heartbeat_at IS NULL OR heartbeat_at < ?1)",
            )?;
            let rows = statement.query_map([format_timestamp(stale_before)], |row| row.get(0))?;
            rows.collect::<Result<_, _>>()?
        };
        let mut runs = Vec::new();
        for id in stale {
            self.conn().execute(
                "UPDATE runs SET status = 'interrupted', exit_reason = 'crashed', owner_pid = NULL WHERE id = ?1 AND status = 'running'",
                [&id],
            )?;
            runs.push(self.run(&id)?);
        }
        Ok(runs)
    }

    pub fn create_session(&mut self, session: &NewSession) -> StoreResult<Session> {
        let id = uuid::Uuid::new_v4().to_string();
        self.conn().execute(
            "INSERT INTO sessions (id, project_id, run_id, task_id, provider, model, origin, objective, status, attempt, started_at, log_path, native_session_id, start_tree) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'running', ?9, ?10, ?11, ?12, ?13)",
            params![id, session.project_id, session.run_id, session.task_id, session.provider, session.model, session.origin.as_str(), session.objective, session.attempt, now_text(), session.log_path, session.native_session_id, session.start_tree],
        )?;
        self.session(&id)
    }

    pub fn session(&self, id: &str) -> StoreResult<Session> {
        self.conn()
            .query_row(
                "SELECT * FROM sessions WHERE id = ?1 OR id LIKE ?1 || '%' ORDER BY id = ?1 DESC LIMIT 1",
                [id],
                session_from_row,
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound(format!("no session matches '{id}'")))
    }

    pub fn session_by_native_id(
        &self,
        provider: &str,
        native_id: &str,
    ) -> StoreResult<Option<Session>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT * FROM sessions WHERE provider = ?1 AND native_session_id = ?2 ORDER BY started_at DESC LIMIT 1",
                params![provider, native_id],
                session_from_row,
            )
            .optional()?)
    }

    pub fn interrupt_orphaned_sessions(&mut self) -> StoreResult<usize> {
        Ok(self.conn().execute(
            "UPDATE sessions SET status = 'interrupted', exit_reason = COALESCE(exit_reason, 'the worker stopped before the session finished'), ended_at = ?1
             WHERE status = 'running' AND run_id IS NOT NULL
               AND run_id IN (SELECT id FROM runs WHERE status != 'running')",
            params![now_text()],
        )?)
    }

    pub fn interrupt_open_sessions(&mut self, run_id: &str) -> StoreResult<usize> {
        Ok(self.conn().execute(
            "UPDATE sessions SET status = 'interrupted', exit_reason = COALESCE(exit_reason, 'the worker stopped before the session finished'), ended_at = ?2
             WHERE run_id = ?1 AND status = 'running'",
            params![run_id, now_text()],
        )?)
    }

    pub fn finish_session(&mut self, id: &str, outcome: &SessionOutcome) -> StoreResult<Session> {
        let usage = &outcome.usage;
        let as_i64 = |value: Option<u64>| value.map(|v| v.min(i64::MAX as u64) as i64);
        self.conn().execute(
            "UPDATE sessions SET status = COALESCE(?2, status), exit_reason = COALESCE(?3, exit_reason), native_session_id = COALESCE(?4, native_session_id), model = COALESCE(?5, model),
                input_tokens = COALESCE(?6, input_tokens), output_tokens = COALESCE(?7, output_tokens), cache_read_tokens = COALESCE(?8, cache_read_tokens), cache_write_tokens = COALESCE(?9, cache_write_tokens),
                cost_usd = COALESCE(?10, cost_usd), usage_source = CASE WHEN ?11 = 'unavailable' THEN usage_source ELSE ?11 END, files_changed = ?12, summary = COALESCE(?13, summary), end_tree = COALESCE(?15, end_tree),
                ended_at = CASE WHEN COALESCE(?2, status) = 'running' THEN ended_at ELSE ?14 END
             WHERE id = ?1",
            params![
                id,
                outcome.status.map(|s| s.as_str()),
                outcome.exit_reason,
                outcome.native_session_id,
                outcome.model,
                as_i64(usage.input_tokens),
                as_i64(usage.output_tokens),
                as_i64(usage.cache_read_tokens),
                as_i64(usage.cache_write_tokens),
                usage.cost_usd,
                usage.source.as_str(),
                to_json(&outcome.files_changed),
                outcome.summary,
                now_text(),
                outcome.end_tree
            ],
        )?;
        self.session(id)
    }

    pub fn list_sessions(
        &self,
        project_id: Option<i64>,
        limit: usize,
    ) -> StoreResult<Vec<Session>> {
        let mut statement = self.conn().prepare(
            "SELECT * FROM sessions WHERE (?1 IS NULL OR project_id = ?1) ORDER BY started_at DESC LIMIT ?2",
        )?;
        let rows = statement.query_map(params![project_id, limit as i64], session_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn sessions_for_task(&self, task_id: i64) -> StoreResult<Vec<Session>> {
        let mut statement = self
            .conn()
            .prepare("SELECT * FROM sessions WHERE task_id = ?1 ORDER BY started_at")?;
        let rows = statement.query_map([task_id], session_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn add_event(&mut self, event: &NewEvent) -> StoreResult<i64> {
        self.conn().execute(
            "INSERT INTO events (project_id, run_id, session_id, task_id, kind, message, payload, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![event.project_id, event.run_id, event.session_id, event.task_id, event.kind, event.message, to_json(&event.payload), now_text()],
        )?;
        Ok(self.conn().last_insert_rowid())
    }

    pub fn events_after(
        &self,
        after_id: i64,
        project_id: Option<i64>,
        limit: usize,
    ) -> StoreResult<Vec<Event>> {
        let mut statement = self.conn().prepare(
            "SELECT * FROM events WHERE id > ?1 AND (?2 IS NULL OR project_id = ?2) ORDER BY id LIMIT ?3",
        )?;
        let rows =
            statement.query_map(params![after_id, project_id, limit as i64], event_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The latest orchestration events, oldest first. What the agent itself did (`agent.*`) is
    /// left out so a busy session can't push run and task events out of the window; use
    /// [`Store::session_events`] for that.
    pub fn recent_events(
        &self,
        project_id: Option<i64>,
        run_id: Option<&str>,
        limit: usize,
    ) -> StoreResult<Vec<Event>> {
        let mut statement = self.conn().prepare(
            "SELECT * FROM events WHERE (?1 IS NULL OR project_id = ?1) AND (?2 IS NULL OR run_id = ?2) AND kind NOT LIKE 'agent.%' ORDER BY id DESC LIMIT ?3",
        )?;
        let rows =
            statement.query_map(params![project_id, run_id, limit as i64], event_from_row)?;
        let mut events: Vec<Event> = rows.collect::<Result<_, _>>()?;
        events.reverse();
        Ok(events)
    }

    /// Every event of one session after `after_id`, oldest first, at most `limit`.
    pub fn session_events(
        &self,
        session_id: &str,
        after_id: i64,
        limit: usize,
    ) -> StoreResult<Vec<Event>> {
        let mut statement = self.conn().prepare(
            "SELECT * FROM events WHERE session_id = ?1 AND id > ?2 ORDER BY id LIMIT ?3",
        )?;
        let rows =
            statement.query_map(params![session_id, after_id, limit as i64], event_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn last_event_at(&self, project_id: i64) -> StoreResult<Option<DateTime<Utc>>> {
        let events: Vec<Event> = self
            .conn()
            .prepare("SELECT * FROM events WHERE project_id = ?1 ORDER BY id DESC LIMIT 1")?
            .query_map(params![project_id], event_from_row)?
            .collect::<Result<_, _>>()?;
        Ok(events.into_iter().next().map(|event| event.created_at))
    }

    pub fn change_fingerprint(&self) -> StoreResult<String> {
        const COUNTED: &[&str] = &[
            "workspaces",
            "projects",
            "components",
            "documents",
            "milestones",
            "features",
            "feature_evidence",
            "requirements",
            "tasks",
            "task_dependencies",
            "task_history",
            "runs",
            "sessions",
            "events",
            "verifications",
            "checkpoints",
            "memories",
            "prompts",
            "prompt_versions",
            "github_cache",
        ];
        let mut parts: Vec<String> = COUNTED
            .iter()
            .map(|table| {
                format!("(SELECT COUNT(*) || '.' || COALESCE(MAX(rowid), 0) FROM {table})")
            })
            .collect();
        parts.extend(
            [
                "(SELECT MAX(updated_at) FROM projects)",
                "(SELECT MAX(updated_at) FROM tasks)",
                "(SELECT MAX(updated_at) FROM features)",
                "(SELECT MAX(updated_at) FROM memories)",
                "(SELECT MAX(fetched_at) FROM github_cache)",
                "(SELECT group_concat(id || status || COALESCE(ended_at, ''), ',') FROM (SELECT id, status, ended_at FROM runs ORDER BY rowid DESC LIMIT 50))",
                "(SELECT group_concat(id || status || COALESCE(ended_at, ''), ',') FROM (SELECT id, status, ended_at FROM sessions ORDER BY rowid DESC LIMIT 50))",
                "(SELECT group_concat(id || status, ',') FROM milestones)",
                "(SELECT group_concat(id || status, ',') FROM requirements)",
            ]
            .map(str::to_string),
        );
        let sql = format!(
            "SELECT {}",
            parts
                .iter()
                .map(|part| format!("COALESCE({part}, '')"))
                .collect::<Vec<_>>()
                .join(" || '|' || ")
        );
        Ok(self.conn().query_row(&sql, [], |row| row.get(0))?)
    }

    pub fn latest_event_id(&self) -> StoreResult<i64> {
        Ok(self
            .conn()
            .query_row("SELECT COALESCE(MAX(id), 0) FROM events", [], |row| {
                row.get(0)
            })?)
    }

    pub fn add_verification(
        &mut self,
        verification: &NewVerification,
    ) -> StoreResult<Verification> {
        self.conn().execute(
            "INSERT INTO verifications (project_id, task_id, run_id, session_id, gate, command, exit_code, passed, output_excerpt, duration_ms, revision, environment, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![verification.project_id, verification.task_id, verification.run_id, verification.session_id, verification.gate, verification.command, verification.exit_code, verification.passed, verification.output_excerpt, verification.duration_ms as i64, verification.revision, verification.environment, now_text()],
        )?;
        let id = self.conn().last_insert_rowid();
        Ok(self.conn().query_row(
            "SELECT * FROM verifications WHERE id = ?1",
            [id],
            verification_from_row,
        )?)
    }

    pub fn verifications(
        &self,
        project_id: i64,
        task_id: Option<i64>,
        limit: usize,
    ) -> StoreResult<Vec<Verification>> {
        let mut statement = self.conn().prepare(
            "SELECT * FROM verifications WHERE project_id = ?1 AND (?2 IS NULL OR task_id = ?2) ORDER BY id DESC LIMIT ?3",
        )?;
        let rows = statement.query_map(
            params![project_id, task_id, limit as i64],
            verification_from_row,
        )?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn add_checkpoint(&mut self, checkpoint: &Checkpoint) -> StoreResult<Checkpoint> {
        self.conn().execute(
            "INSERT INTO checkpoints (project_id, run_id, task_id, session_id, summary, git_head, git_dirty, data, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![checkpoint.project_id, checkpoint.run_id, checkpoint.task_id, checkpoint.session_id, checkpoint.summary, checkpoint.git_head, checkpoint.git_dirty, to_json(&checkpoint.data), now_text()],
        )?;
        let id = self.conn().last_insert_rowid();
        Ok(self.conn().query_row(
            "SELECT * FROM checkpoints WHERE id = ?1",
            [id],
            checkpoint_from_row,
        )?)
    }

    pub fn checkpoint(&self, project_id: i64, id: i64) -> StoreResult<Option<Checkpoint>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT * FROM checkpoints WHERE id = ?1 AND project_id = ?2",
                params![id, project_id],
                checkpoint_from_row,
            )
            .optional()?)
    }

    pub fn checkpoints(
        &self,
        project_id: i64,
        task_id: Option<i64>,
        limit: usize,
    ) -> StoreResult<Vec<Checkpoint>> {
        let mut statement = self.conn().prepare(
            "SELECT * FROM checkpoints WHERE project_id = ?1 AND (?2 IS NULL OR task_id = ?2) ORDER BY id DESC LIMIT ?3",
        )?;
        let rows = statement.query_map(
            params![project_id, task_id, limit as i64],
            checkpoint_from_row,
        )?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn set_provider_state(
        &mut self,
        provider: &str,
        status: &str,
        reason: Option<&str>,
        resume_at: Option<DateTime<Utc>>,
        failure: bool,
    ) -> StoreResult<()> {
        self.conn().execute(
            "INSERT INTO provider_state (provider, status, reason, resume_at, consecutive_failures, updated_at) VALUES (?1, ?2, ?3, ?4, CASE WHEN ?5 THEN 1 ELSE 0 END, ?6)
             ON CONFLICT (provider) DO UPDATE SET status = excluded.status, reason = excluded.reason, resume_at = excluded.resume_at,
                consecutive_failures = CASE WHEN ?5 THEN provider_state.consecutive_failures + 1 ELSE 0 END, updated_at = excluded.updated_at",
            params![provider, status, reason, resume_at.map(format_timestamp), failure, now_text()],
        )?;
        Ok(())
    }

    pub fn provider_state(&self, provider: &str) -> StoreResult<Option<ProviderState>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT * FROM provider_state WHERE provider = ?1",
                [provider],
                |row| {
                    Ok(ProviderState {
                        provider: row.get("provider")?,
                        status: row.get("status")?,
                        reason: row.get("reason")?,
                        resume_at: optional_timestamp(row, "resume_at")?,
                        consecutive_failures: row.get("consecutive_failures")?,
                        updated_at: timestamp(row, "updated_at")?,
                    })
                },
            )
            .optional()?)
    }

    pub fn put_github_cache(
        &mut self,
        project_id: i64,
        kind: &str,
        payload: &serde_json::Value,
    ) -> StoreResult<()> {
        self.conn().execute(
            "INSERT INTO github_cache (project_id, kind, payload, fetched_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (project_id, kind) DO UPDATE SET payload = excluded.payload, fetched_at = excluded.fetched_at",
            params![project_id, kind, to_json(payload), now_text()],
        )?;
        Ok(())
    }

    pub fn github_cache(
        &self,
        project_id: i64,
        kind: &str,
    ) -> StoreResult<Option<(serde_json::Value, DateTime<Utc>)>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT payload, fetched_at FROM github_cache WHERE project_id = ?1 AND kind = ?2",
                params![project_id, kind],
                |row| Ok((json(row, "payload")?, timestamp(row, "fetched_at")?)),
            )
            .optional()?)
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
                name: "Runs".into(),
                root_path: "/runs".into(),
                ..NewProject::default()
            })
            .expect("project");
        (store, project.id)
    }

    fn new_run(project_id: i64) -> NewRun {
        NewRun {
            project_id,
            provider: "fake".into(),
            workflow: "default".into(),
            mode: ExecutionMode::Task,
            scope: RunScope::default(),
            budget: RunBudget::default(),
            allow_provider_fallback: false,
            status: RunStatus::Queued,
        }
    }

    #[test]
    fn claims_runs_once_and_recovers_stale_ones() {
        let (mut store, project) = setup();
        let run = store.create_run(&new_run(project)).expect("run");
        let stale_before = Utc::now() - Duration::minutes(2);
        assert!(store.claim_run(&run.id, 10, stale_before).expect("claim"));
        assert!(
            !store
                .claim_run(&run.id, 11, stale_before)
                .expect("second claim")
        );
        let future = Utc::now() + Duration::minutes(1);
        let interrupted = store.mark_stale_runs_interrupted(future).expect("stale");
        assert_eq!(interrupted.len(), 1);
        assert_eq!(interrupted[0].status, RunStatus::Interrupted);
        assert!(store.claim_run(&run.id, 12, stale_before).expect("reclaim"));
    }

    #[test]
    fn stop_request_on_idle_run_finishes_it() {
        let (mut store, project) = setup();
        let run = store.create_run(&new_run(project)).expect("run");
        let stopped = store.request_run_stop(&run.id[..8]).expect("stop");
        assert_eq!(stopped.status, RunStatus::Stopped);
        assert!(store.queue_run(&run.id).is_err());
    }

    #[test]
    fn records_session_usage_with_source() {
        let (mut store, project) = setup();
        let session = store
            .create_session(&NewSession {
                project_id: project,
                run_id: None,
                task_id: None,
                provider: "claude".into(),
                model: None,
                origin: SessionOrigin::AgentRunner,
                objective: Some("x".into()),
                attempt: 1,
                log_path: None,
                native_session_id: None,
                start_tree: None,
            })
            .expect("session");
        let finished = store
            .finish_session(
                &session.id,
                &SessionOutcome {
                    status: Some(SessionStatus::Succeeded),
                    usage: Usage {
                        input_tokens: Some(120),
                        output_tokens: Some(30),
                        source: UsageSource::ProviderReported,
                        ..Usage::default()
                    },
                    native_session_id: Some("native-1".into()),
                    ..SessionOutcome::default()
                },
            )
            .expect("finish");
        assert_eq!(finished.usage.input_tokens, Some(120));
        assert_eq!(finished.usage.source, UsageSource::ProviderReported);
        assert!(finished.ended_at.is_some());
        assert!(
            store
                .session_by_native_id("claude", "native-1")
                .expect("lookup")
                .is_some()
        );
    }

    #[test]
    fn events_stream_in_order() {
        let (mut store, project) = setup();
        for index in 0..3 {
            store
                .add_event(&NewEvent {
                    project_id: Some(project),
                    kind: "test".into(),
                    message: format!("event {index}"),
                    ..NewEvent::default()
                })
                .expect("event");
        }
        let events = store.events_after(1, Some(project), 10).expect("events");
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].message, "event 1");
    }
}

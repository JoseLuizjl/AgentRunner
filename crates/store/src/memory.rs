use agent_runner_core::text::{content_hash, normalized_hash};
use agent_runner_core::{DomainError, Memory, MemoryKind, Provenance};
use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, Row, params};
use serde::Serialize;

use crate::projects::fts_query;
use crate::rows::{enumeration, json, now_text, timestamp, to_json};
use crate::{Store, StoreError, StoreResult};

#[derive(Debug, Clone)]
pub struct NewMemory {
    pub project_id: i64,
    pub kind: MemoryKind,
    pub title: String,
    pub body: String,
    pub tags: Vec<String>,
    pub provenance: Provenance,
    pub task_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MemorySearchHit {
    pub memory: Memory,
    pub snippet: String,
    pub score: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PromptSummary {
    pub id: i64,
    pub project_id: Option<i64>,
    pub name: String,
    pub category: String,
    pub latest_version: i64,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PromptVersion {
    pub version: i64,
    pub body: String,
    pub content_hash: String,
    pub source_path: Option<String>,
    pub note: Option<String>,
    pub created_at: DateTime<Utc>,
}

fn memory_from_row(row: &Row<'_>) -> rusqlite::Result<Memory> {
    Ok(Memory {
        id: row.get("id")?,
        project_id: row.get("project_id")?,
        kind: enumeration(row, "kind")?,
        title: row.get("title")?,
        body: row.get("body")?,
        tags: json(row, "tags")?,
        provenance: json::<Provenance>(row, "provenance")?,
        task_id: row.get("task_id")?,
        content_hash: row.get("content_hash")?,
        stale: row.get("stale")?,
        created_at: timestamp(row, "created_at")?,
        updated_at: timestamp(row, "updated_at")?,
    })
}

fn prompt_version_from_row(row: &Row<'_>) -> rusqlite::Result<PromptVersion> {
    Ok(PromptVersion {
        version: row.get("version")?,
        body: row.get("body")?,
        content_hash: row.get("content_hash")?,
        source_path: row.get("source_path")?,
        note: row.get("note")?,
        created_at: timestamp(row, "created_at")?,
    })
}

impl Store {
    pub fn add_memory(&mut self, memory: &NewMemory) -> StoreResult<(Memory, bool)> {
        if memory.title.trim().is_empty() || memory.body.trim().is_empty() {
            return Err(DomainError::Invalid("memory title and body are required".into()).into());
        }
        let hash = normalized_hash(&format!(
            "{}\n{}\n{}",
            memory.kind, memory.title, memory.body
        ));
        let existing = self
            .conn()
            .query_row(
                "SELECT * FROM memories WHERE project_id = ?1 AND content_hash = ?2",
                params![memory.project_id, hash],
                memory_from_row,
            )
            .optional()?;
        if let Some(existing) = existing {
            self.conn().execute(
                "UPDATE memories SET updated_at = ?2, stale = 0 WHERE id = ?1",
                params![existing.id, now_text()],
            )?;
            return Ok((self.memory(existing.id)?, false));
        }
        let now = now_text();
        self.conn().execute(
            "INSERT INTO memories (project_id, kind, title, body, tags, provenance, task_id, content_hash, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
            params![memory.project_id, memory.kind.as_str(), memory.title.trim(), memory.body.trim(), to_json(&memory.tags), to_json(&memory.provenance), memory.task_id, hash, now],
        )?;
        let id = self.conn().last_insert_rowid();
        Ok((self.memory(id)?, true))
    }

    pub fn memory(&self, id: i64) -> StoreResult<Memory> {
        self.conn()
            .query_row(
                "SELECT * FROM memories WHERE id = ?1",
                [id],
                memory_from_row,
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound(format!("memory #{id}")))
    }

    pub fn list_memories(
        &self,
        project_id: i64,
        kinds: &[MemoryKind],
        task_id: Option<i64>,
        limit: usize,
    ) -> StoreResult<Vec<Memory>> {
        let mut statement = self.conn().prepare(
            "SELECT * FROM memories WHERE project_id = ?1 AND (?2 IS NULL OR task_id = ?2) ORDER BY updated_at DESC, id DESC",
        )?;
        let rows = statement.query_map(params![project_id, task_id], memory_from_row)?;
        let memories: Vec<Memory> = rows.collect::<Result<_, _>>()?;
        Ok(memories
            .into_iter()
            .filter(|memory| kinds.is_empty() || kinds.contains(&memory.kind))
            .take(limit)
            .collect())
    }

    pub fn memories_missing_embeddings(
        &self,
        project_id: i64,
        model: &str,
        limit: usize,
    ) -> StoreResult<Vec<Memory>> {
        let mut statement = self.conn().prepare(
            "SELECT m.* FROM memories m
             LEFT JOIN memory_embeddings e ON e.memory_id = m.id AND e.model = ?2
             WHERE m.project_id = ?1 AND m.stale = 0 AND (e.memory_id IS NULL OR e.content_hash != m.content_hash)
             ORDER BY m.updated_at DESC LIMIT ?3",
        )?;
        let rows =
            statement.query_map(params![project_id, model, limit as i64], memory_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn put_memory_embedding(
        &mut self,
        memory_id: i64,
        model: &str,
        content_hash: &str,
        vector: &[f32],
    ) -> StoreResult<()> {
        let bytes: Vec<u8> = vector.iter().flat_map(|v| v.to_le_bytes()).collect();
        self.conn().execute(
            "INSERT INTO memory_embeddings (memory_id, model, content_hash, dimensions, vector, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (memory_id, model) DO UPDATE SET content_hash = excluded.content_hash,
                dimensions = excluded.dimensions, vector = excluded.vector, created_at = excluded.created_at",
            params![memory_id, model, content_hash, vector.len() as i64, bytes, now_text()],
        )?;
        Ok(())
    }

    pub fn memory_embeddings(
        &self,
        project_id: i64,
        model: &str,
    ) -> StoreResult<Vec<(Memory, Vec<f32>)>> {
        let mut statement = self.conn().prepare(
            "SELECT m.*, e.vector AS embedding FROM memory_embeddings e JOIN memories m ON m.id = e.memory_id
             WHERE m.project_id = ?1 AND e.model = ?2 AND m.stale = 0 AND e.content_hash = m.content_hash",
        )?;
        let rows = statement.query_map(params![project_id, model], |row| {
            let bytes: Vec<u8> = row.get("embedding")?;
            let vector = bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|chunk| f32::from_le_bytes(*chunk))
                .collect();
            Ok((memory_from_row(row)?, vector))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn search_memories(
        &self,
        project_id: i64,
        query: &str,
        kinds: &[MemoryKind],
        limit: usize,
    ) -> StoreResult<Vec<MemorySearchHit>> {
        let Some(expression) = fts_query(query) else {
            return Ok(Vec::new());
        };
        let mut statement = self.conn().prepare(
            "SELECT m.*, snippet(memories_fts, 1, '[', ']', ' … ', 20) AS snippet, bm25(memories_fts) AS score
             FROM memories_fts JOIN memories m ON m.id = memories_fts.rowid
             WHERE memories_fts MATCH ?1 AND m.project_id = ?2
             ORDER BY m.stale, score LIMIT ?3",
        )?;
        let fetch = (limit * 4).max(limit) as i64;
        let rows = statement.query_map(params![expression, project_id, fetch], |row| {
            Ok(MemorySearchHit {
                memory: memory_from_row(row)?,
                snippet: row.get("snippet")?,
                score: row.get("score")?,
            })
        })?;
        let hits: Vec<MemorySearchHit> = rows.collect::<Result<_, _>>()?;
        Ok(hits
            .into_iter()
            .filter(|hit| kinds.is_empty() || kinds.contains(&hit.memory.kind))
            .take(limit)
            .collect())
    }

    pub fn delete_memory(&mut self, project_id: i64, id: i64) -> StoreResult<()> {
        let removed = self.conn().execute(
            "DELETE FROM memories WHERE id = ?1 AND project_id = ?2",
            params![id, project_id],
        )?;
        if removed == 0 {
            return Err(StoreError::NotFound(format!(
                "memory #{id} does not belong to this project"
            )));
        }
        Ok(())
    }

    pub fn set_memory_stale(&mut self, project_id: i64, id: i64, stale: bool) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE memories SET stale = ?3, updated_at = ?4 WHERE id = ?1 AND project_id = ?2",
            params![id, project_id, stale, now_text()],
        )?;
        Ok(())
    }

    pub fn mark_memories_stale_before(
        &mut self,
        project_id: i64,
        kinds: &[MemoryKind],
        before: DateTime<Utc>,
    ) -> StoreResult<usize> {
        let mut updated = 0;
        for kind in kinds {
            updated += self.conn().execute(
                "UPDATE memories SET stale = 1 WHERE project_id = ?1 AND kind = ?2 AND updated_at < ?3 AND stale = 0",
                params![project_id, kind.as_str(), crate::rows::format_timestamp(before)],
            )?;
        }
        Ok(updated)
    }

    pub fn import_prompt(
        &mut self,
        project_id: Option<i64>,
        name: &str,
        category: &str,
        body: &str,
        source_path: Option<&str>,
        note: Option<&str>,
    ) -> StoreResult<(PromptSummary, Option<i64>)> {
        let hash = content_hash(body);
        let created_version = self.write(|tx| {
            let prompt_id: i64 = match tx
                .query_row(
                    "SELECT id FROM prompts WHERE COALESCE(project_id, 0) = COALESCE(?1, 0) AND name = ?2",
                    params![project_id, name],
                    |row| row.get(0),
                )
                .optional()?
            {
                Some(id) => id,
                None => {
                    tx.execute(
                        "INSERT INTO prompts (project_id, name, category, created_at) VALUES (?1, ?2, ?3, ?4)",
                        params![project_id, name, category, now_text()],
                    )?;
                    tx.last_insert_rowid()
                }
            };
            let latest: Option<(i64, String)> = tx
                .query_row(
                    "SELECT version, content_hash FROM prompt_versions WHERE prompt_id = ?1 ORDER BY version DESC LIMIT 1",
                    [prompt_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            if latest.as_ref().is_some_and(|(_, latest_hash)| latest_hash == &hash) {
                return Ok((prompt_id, None));
            }
            let version = latest.map(|(version, _)| version + 1).unwrap_or(1);
            tx.execute(
                "INSERT INTO prompt_versions (prompt_id, version, body, content_hash, source_path, note, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![prompt_id, version, body, hash, source_path, note, now_text()],
            )?;
            Ok((prompt_id, Some(version)))
        })?;
        let (prompt_id, version) = created_version;
        Ok((self.prompt_summary(prompt_id)?, version))
    }

    fn prompt_summary(&self, id: i64) -> StoreResult<PromptSummary> {
        Ok(self.conn().query_row(
            "SELECT p.*, COALESCE((SELECT MAX(version) FROM prompt_versions v WHERE v.prompt_id = p.id), 0) AS latest FROM prompts p WHERE p.id = ?1",
            [id],
            |row| {
                Ok(PromptSummary {
                    id: row.get("id")?,
                    project_id: row.get("project_id")?,
                    name: row.get("name")?,
                    category: row.get("category")?,
                    latest_version: row.get("latest")?,
                    created_at: timestamp(row, "created_at")?,
                })
            },
        )?)
    }

    pub fn list_prompts(&self, project_id: Option<i64>) -> StoreResult<Vec<PromptSummary>> {
        let ids: Vec<i64> = {
            let mut statement = self.conn().prepare(
                "SELECT id FROM prompts WHERE project_id IS NULL OR project_id = ?1 ORDER BY name",
            )?;
            let rows = statement.query_map([project_id], |row| row.get(0))?;
            rows.collect::<Result<_, _>>()?
        };
        ids.into_iter().map(|id| self.prompt_summary(id)).collect()
    }

    pub fn find_prompt(&self, project_id: Option<i64>, name: &str) -> StoreResult<PromptSummary> {
        let id: Option<i64> = self
            .conn()
            .query_row(
                "SELECT id FROM prompts WHERE name = ?2 AND (project_id = ?1 OR project_id IS NULL) ORDER BY project_id IS NULL LIMIT 1",
                params![project_id, name],
                |row| row.get(0),
            )
            .optional()?;
        let id = id.ok_or_else(|| StoreError::NotFound(format!("no prompt named '{name}'")))?;
        self.prompt_summary(id)
    }

    pub fn prompt_versions(&self, prompt_id: i64) -> StoreResult<Vec<PromptVersion>> {
        let mut statement = self
            .conn()
            .prepare("SELECT * FROM prompt_versions WHERE prompt_id = ?1 ORDER BY version")?;
        let rows = statement.query_map([prompt_id], prompt_version_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NewProject;

    fn setup() -> (Store, i64, i64) {
        let mut store = Store::open_in_memory().expect("store");
        let a = store
            .insert_project(&NewProject {
                name: "Alpha".into(),
                root_path: "/a".into(),
                ..NewProject::default()
            })
            .expect("a");
        let b = store
            .insert_project(&NewProject {
                name: "Beta".into(),
                root_path: "/b".into(),
                ..NewProject::default()
            })
            .expect("b");
        (store, a.id, b.id)
    }

    fn memory(project_id: i64, title: &str, body: &str) -> NewMemory {
        NewMemory {
            project_id,
            kind: MemoryKind::Failure,
            title: title.into(),
            body: body.into(),
            tags: vec!["build".into()],
            provenance: Provenance::default(),
            task_id: None,
        }
    }

    #[test]
    fn deduplicates_and_isolates_projects() {
        let (mut store, a, b) = setup();
        let (_, inserted) = store
            .add_memory(&memory(a, "Linker error", "Install the MSVC build tools"))
            .expect("insert");
        assert!(inserted);
        let (_, inserted) = store
            .add_memory(&memory(a, "linker  error", "install the MSVC build tools"))
            .expect("dup");
        assert!(!inserted);
        store
            .add_memory(&memory(b, "Linker error", "Different project"))
            .expect("other project");
        let hits = store.search_memories(a, "linker", &[], 10).expect("search");
        assert_eq!(hits.len(), 1);
        assert!(hits[0].memory.body.contains("MSVC"));
        assert!(store.delete_memory(b, hits[0].memory.id).is_err());
    }

    #[test]
    fn versions_prompts_only_when_content_changes() {
        let (mut store, a, _) = setup();
        let (_, v1) = store
            .import_prompt(Some(a), "spec", "spec", "Build it", None, None)
            .expect("v1");
        let (_, same) = store
            .import_prompt(Some(a), "spec", "spec", "Build it", None, None)
            .expect("same");
        let (summary, v2) = store
            .import_prompt(Some(a), "spec", "spec", "Build it well", None, None)
            .expect("v2");
        assert_eq!((v1, same, v2), (Some(1), None, Some(2)));
        assert_eq!(summary.latest_version, 2);
        assert_eq!(
            store.prompt_versions(summary.id).expect("versions").len(),
            2
        );
    }
}

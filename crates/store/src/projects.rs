use agent_runner_core::text::{derive_key, slugify};
use agent_runner_core::{
    Component, ComponentKind, Document, DocumentKind, OperatingMode, OrganizationLevel, Project,
    ProjectProfile, ProjectState, Trust, Workspace,
};
use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, Row, params};

use crate::rows::{
    enumeration, format_timestamp, json, now_text, optional_timestamp, timestamp, to_json,
};
use crate::{Store, StoreError, StoreResult};

#[derive(Debug, Clone, Default)]
pub struct NewProject {
    pub name: String,
    pub root_path: String,
    pub workspace_id: Option<i64>,
    pub description: Option<String>,
    pub profiles: Vec<ProjectProfile>,
    pub stack: Vec<String>,
    pub key: Option<String>,
    pub slug: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NewComponent {
    pub path: String,
    pub name: String,
    pub kind: ComponentKind,
    pub stack: Vec<String>,
    pub vcs_remote: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NewDocument {
    pub path: String,
    pub kind: DocumentKind,
    pub trust: Trust,
    pub title: Option<String>,
    pub size_bytes: u64,
    pub content_hash: String,
    pub modified_at: Option<DateTime<Utc>>,
    pub body: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DocumentHit {
    pub document: Document,
    pub snippet: String,
}

const PROJECT_COLUMNS: &str = "id, slug, key, name, root_path, workspace_id, description, profiles, stack, org_level, mode, state, created_at, updated_at, last_scanned_at";
const DOCUMENT_COLUMNS: &str =
    "id, project_id, path, kind, trust, title, size_bytes, content_hash, modified_at, indexed_at";

fn workspace_from_row(row: &Row<'_>) -> rusqlite::Result<Workspace> {
    Ok(Workspace {
        id: row.get("id")?,
        path: row.get("path")?,
        name: row.get("name")?,
        max_depth: row.get("max_depth")?,
        exclusions: json(row, "exclusions")?,
        created_at: timestamp(row, "created_at")?,
        last_scanned_at: optional_timestamp(row, "last_scanned_at")?,
    })
}

fn project_from_row(row: &Row<'_>) -> rusqlite::Result<Project> {
    Ok(Project {
        id: row.get("id")?,
        slug: row.get("slug")?,
        key: row.get("key")?,
        name: row.get("name")?,
        root_path: row.get("root_path")?,
        workspace_id: row.get("workspace_id")?,
        description: row.get("description")?,
        profiles: json(row, "profiles")?,
        stack: json(row, "stack")?,
        org_level: enumeration::<OrganizationLevel>(row, "org_level")?,
        mode: enumeration::<OperatingMode>(row, "mode")?,
        state: enumeration::<ProjectState>(row, "state")?,
        created_at: timestamp(row, "created_at")?,
        updated_at: timestamp(row, "updated_at")?,
        last_scanned_at: optional_timestamp(row, "last_scanned_at")?,
    })
}

fn component_from_row(row: &Row<'_>) -> rusqlite::Result<Component> {
    Ok(Component {
        id: row.get("id")?,
        project_id: row.get("project_id")?,
        path: row.get("path")?,
        name: row.get("name")?,
        kind: enumeration(row, "kind")?,
        stack: json(row, "stack")?,
        vcs_remote: row.get("vcs_remote")?,
    })
}

fn document_from_row(row: &Row<'_>) -> rusqlite::Result<Document> {
    Ok(Document {
        id: row.get("id")?,
        project_id: row.get("project_id")?,
        path: row.get("path")?,
        kind: enumeration(row, "kind")?,
        trust: enumeration(row, "trust")?,
        title: row.get("title")?,
        size_bytes: row.get::<_, i64>("size_bytes")?.max(0) as u64,
        content_hash: row.get("content_hash")?,
        modified_at: optional_timestamp(row, "modified_at")?,
        indexed_at: timestamp(row, "indexed_at")?,
    })
}

const STOPWORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "but", "by", "can", "do", "does", "for", "from",
    "had", "has", "have", "how", "if", "in", "into", "is", "it", "its", "not", "of", "on", "or",
    "our", "so", "that", "the", "their", "them", "then", "there", "these", "they", "this", "to",
    "was", "we", "were", "what", "when", "where", "which", "who", "why", "will", "with", "you",
    "your",
];

pub(crate) fn fts_query(input: &str) -> Option<String> {
    let words: Vec<String> = input
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|term| term.chars().count() >= 2)
        .map(str::to_lowercase)
        .collect();
    let meaningful: Vec<&String> = words
        .iter()
        .filter(|word| !STOPWORDS.contains(&word.as_str()))
        .collect();
    let chosen: Vec<&String> = if meaningful.is_empty() {
        words.iter().collect()
    } else {
        meaningful
    };
    let terms: Vec<String> = chosen
        .into_iter()
        .take(16)
        .map(|term| format!("\"{term}\"*"))
        .collect();
    if terms.is_empty() {
        None
    } else {
        Some(terms.join(" OR "))
    }
}

impl Store {
    pub fn add_workspace(
        &mut self,
        path: &str,
        name: &str,
        max_depth: u32,
        exclusions: &[String],
    ) -> StoreResult<Workspace> {
        let existing = self.workspace_by_path(path)?;
        if existing.is_some() {
            return Err(StoreError::Conflict(format!(
                "workspace {path} is already registered"
            )));
        }
        self.conn().execute(
            "INSERT INTO workspaces (path, name, max_depth, exclusions, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![path, name, max_depth, to_json(&exclusions), now_text()],
        )?;
        self.workspace_by_path(path)?
            .ok_or_else(|| StoreError::NotFound(format!("workspace {path}")))
    }

    pub fn workspace_by_path(&self, path: &str) -> StoreResult<Option<Workspace>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT * FROM workspaces WHERE path = ?1",
                [path],
                workspace_from_row,
            )
            .optional()?)
    }

    pub fn workspace(&self, id: i64) -> StoreResult<Workspace> {
        self.conn()
            .query_row(
                "SELECT * FROM workspaces WHERE id = ?1",
                [id],
                workspace_from_row,
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound(format!("workspace #{id}")))
    }

    pub fn list_workspaces(&self) -> StoreResult<Vec<Workspace>> {
        let mut statement = self
            .conn()
            .prepare("SELECT * FROM workspaces ORDER BY path")?;
        let rows = statement.query_map([], workspace_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn remove_workspace(&mut self, path: &str) -> StoreResult<()> {
        let removed = self
            .conn()
            .execute("DELETE FROM workspaces WHERE path = ?1", [path])?;
        if removed == 0 {
            return Err(StoreError::NotFound(format!(
                "workspace {path} is not registered"
            )));
        }
        Ok(())
    }

    pub fn mark_workspace_scanned(&mut self, id: i64) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE workspaces SET last_scanned_at = ?2 WHERE id = ?1",
            params![id, now_text()],
        )?;
        Ok(())
    }

    pub fn insert_project(&mut self, project: &NewProject) -> StoreResult<Project> {
        if self.project_by_path(&project.root_path)?.is_some() {
            return Err(StoreError::Conflict(format!(
                "a project is already registered at {}",
                project.root_path
            )));
        }
        let now = now_text();
        let id = self.write(|tx| {
            let base_slug = project.slug.clone().unwrap_or_else(|| slugify(&project.name));
            let base_key = project
                .key
                .clone()
                .unwrap_or_else(|| derive_key(&project.name))
                .to_ascii_uppercase();
            let unique = |column: &str, base: &str, separator: &str| -> StoreResult<String> {
                let mut candidate = base.to_string();
                let mut counter = 2;
                loop {
                    let taken: bool = tx.query_row(
                        &format!("SELECT EXISTS(SELECT 1 FROM projects WHERE {column} = ?1)"),
                        [&candidate],
                        |row| row.get(0),
                    )?;
                    if !taken {
                        return Ok(candidate);
                    }
                    candidate = format!("{base}{separator}{counter}");
                    counter += 1;
                }
            };
            let slug = unique("slug", &base_slug, "-")?;
            let key = unique("key", &base_key, "")?;
            tx.execute(
                "INSERT INTO projects (slug, key, name, root_path, workspace_id, description, profiles, stack, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
                params![
                    slug,
                    key,
                    project.name,
                    project.root_path,
                    project.workspace_id,
                    project.description,
                    to_json(&project.profiles),
                    to_json(&project.stack),
                    now
                ],
            )?;
            Ok(tx.last_insert_rowid())
        })?;
        self.project(id)
    }

    pub fn project(&self, id: i64) -> StoreResult<Project> {
        self.conn()
            .query_row(
                &format!("SELECT {PROJECT_COLUMNS} FROM projects WHERE id = ?1"),
                [id],
                project_from_row,
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound(format!("project #{id}")))
    }

    pub fn project_by_path(&self, root_path: &str) -> StoreResult<Option<Project>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {PROJECT_COLUMNS} FROM projects WHERE root_path = ?1"),
                [root_path],
                project_from_row,
            )
            .optional()?)
    }

    pub fn find_project(&self, reference: &str) -> StoreResult<Project> {
        let found = self
            .conn()
            .query_row(
                &format!(
                    "SELECT {PROJECT_COLUMNS} FROM projects WHERE slug = ?1 OR key = upper(?1) OR root_path = ?1 OR CAST(id AS TEXT) = ?1 LIMIT 1"
                ),
                [reference],
                project_from_row,
            )
            .optional()?;
        found.ok_or_else(|| StoreError::NotFound(format!("no project matches '{reference}'")))
    }

    pub fn project_containing(&self, path: &str) -> StoreResult<Option<Project>> {
        let normalized = path.trim_end_matches(['/', '\\']).to_string();
        let projects = self.list_projects()?;
        Ok(projects
            .into_iter()
            .filter(|project| {
                let root = project.root_path.trim_end_matches(['/', '\\']);
                normalized == root
                    || normalized
                        .strip_prefix(root)
                        .is_some_and(|rest| rest.starts_with(['/', '\\']))
            })
            .max_by_key(|project| project.root_path.len()))
    }

    pub fn list_projects(&self) -> StoreResult<Vec<Project>> {
        let mut statement = self.conn().prepare(&format!(
            "SELECT {PROJECT_COLUMNS} FROM projects ORDER BY name COLLATE NOCASE"
        ))?;
        let rows = statement.query_map([], project_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn update_project_detection(
        &mut self,
        id: i64,
        stack: &[String],
        profiles: &[ProjectProfile],
        description: Option<&str>,
    ) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE projects SET stack = ?2, profiles = ?3, description = COALESCE(description, ?4), state = 'active', updated_at = ?5, last_scanned_at = ?5 WHERE id = ?1",
            params![id, to_json(&stack), to_json(&profiles), description, now_text()],
        )?;
        Ok(())
    }

    pub fn update_project_settings(
        &mut self,
        id: i64,
        name: Option<&str>,
        description: Option<&str>,
        mode: Option<OperatingMode>,
        org_level: Option<OrganizationLevel>,
        profiles: Option<&[ProjectProfile]>,
    ) -> StoreResult<Project> {
        self.conn().execute(
            "UPDATE projects SET name = COALESCE(?2, name), description = COALESCE(?3, description), mode = COALESCE(?4, mode), org_level = COALESCE(?5, org_level), profiles = COALESCE(?6, profiles), updated_at = ?7 WHERE id = ?1",
            params![
                id,
                name,
                description,
                mode.map(|m| m.as_str()),
                org_level.map(|l| l.as_str()),
                profiles.map(|p| to_json(&p)),
                now_text()
            ],
        )?;
        self.project(id)
    }

    pub fn trusted_config_hash(&self, id: i64) -> StoreResult<Option<String>> {
        Ok(self.conn().query_row(
            "SELECT trusted_config_hash FROM projects WHERE id = ?1",
            [id],
            |row| row.get(0),
        )?)
    }

    pub fn set_trusted_config_hash(&mut self, id: i64, hash: Option<&str>) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE projects SET trusted_config_hash = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, hash, now_text()],
        )?;
        Ok(())
    }

    pub fn set_project_state(&mut self, id: i64, state: ProjectState) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE projects SET state = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, state.as_str(), now_text()],
        )?;
        Ok(())
    }

    pub fn relocate_project(&mut self, id: i64, root_path: &str) -> StoreResult<()> {
        if let Some(other) = self.project_by_path(root_path)?
            && other.id != id
        {
            return Err(StoreError::Conflict(format!(
                "{root_path} already belongs to project '{}'",
                other.slug
            )));
        }
        self.conn().execute(
            "UPDATE projects SET root_path = ?2, state = 'active', updated_at = ?3 WHERE id = ?1",
            params![id, root_path, now_text()],
        )?;
        Ok(())
    }

    pub fn remove_project(&mut self, id: i64) -> StoreResult<()> {
        self.write(|tx| {
            tx.execute("DELETE FROM documents_fts WHERE project_id = ?1", [id])?;
            tx.execute("DELETE FROM projects WHERE id = ?1", [id])?;
            Ok(())
        })
    }

    pub fn replace_components(
        &mut self,
        project_id: i64,
        components: &[NewComponent],
    ) -> StoreResult<()> {
        self.write(|tx| {
            let mut keep = Vec::with_capacity(components.len());
            for component in components {
                tx.execute(
                    "INSERT INTO components (project_id, path, name, kind, stack, vcs_remote) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT (project_id, path) DO UPDATE SET name = excluded.name, kind = excluded.kind, stack = excluded.stack, vcs_remote = excluded.vcs_remote",
                    params![
                        project_id,
                        component.path,
                        component.name,
                        component.kind.as_str(),
                        to_json(&component.stack),
                        component.vcs_remote
                    ],
                )?;
                keep.push(component.path.clone());
            }
            let existing: Vec<String> = {
                let mut statement = tx.prepare("SELECT path FROM components WHERE project_id = ?1")?;
                let rows = statement.query_map([project_id], |row| row.get(0))?;
                rows.collect::<Result<_, _>>()?
            };
            for path in existing.iter().filter(|path| !keep.contains(path)) {
                tx.execute(
                    "DELETE FROM components WHERE project_id = ?1 AND path = ?2",
                    params![project_id, path],
                )?;
            }
            Ok(())
        })
    }

    pub fn list_components(&self, project_id: i64) -> StoreResult<Vec<Component>> {
        let mut statement = self
            .conn()
            .prepare("SELECT * FROM components WHERE project_id = ?1 ORDER BY path")?;
        let rows = statement.query_map([project_id], component_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn upsert_document(
        &mut self,
        project_id: i64,
        document: &NewDocument,
    ) -> StoreResult<bool> {
        self.write(|tx| {
            let existing: Option<(i64, String)> = tx
                .query_row(
                    "SELECT id, content_hash FROM documents WHERE project_id = ?1 AND path = ?2",
                    params![project_id, document.path],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            if let Some((_, hash)) = &existing
                && hash == &document.content_hash
            {
                return Ok(false);
            }
            let modified = document.modified_at.map(format_timestamp);
            let id = match existing {
                Some((id, _)) => {
                    tx.execute(
                        "UPDATE documents SET kind = ?2, trust = ?3, title = ?4, size_bytes = ?5, content_hash = ?6, modified_at = ?7, indexed_at = ?8 WHERE id = ?1",
                        params![id, document.kind.as_str(), document.trust.as_str(), document.title, document.size_bytes as i64, document.content_hash, modified, now_text()],
                    )?;
                    tx.execute("DELETE FROM documents_fts WHERE document_id = ?1", [id])?;
                    id
                }
                None => {
                    tx.execute(
                        "INSERT INTO documents (project_id, path, kind, trust, title, size_bytes, content_hash, modified_at, indexed_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                        params![project_id, document.path, document.kind.as_str(), document.trust.as_str(), document.title, document.size_bytes as i64, document.content_hash, modified, now_text()],
                    )?;
                    tx.last_insert_rowid()
                }
            };
            if let Some(body) = &document.body {
                tx.execute(
                    "INSERT INTO documents_fts (title, body, document_id, project_id) VALUES (?1, ?2, ?3, ?4)",
                    params![document.title.clone().unwrap_or_default(), body, id, project_id],
                )?;
            }
            Ok(true)
        })
    }

    pub fn prune_documents(
        &mut self,
        project_id: i64,
        keep_paths: &[String],
    ) -> StoreResult<usize> {
        let existing = self.list_documents(project_id, None)?;
        let stale: Vec<i64> = existing
            .iter()
            .filter(|document| !keep_paths.contains(&document.path))
            .map(|document| document.id)
            .collect();
        self.write(|tx| {
            for id in &stale {
                tx.execute("DELETE FROM documents_fts WHERE document_id = ?1", [id])?;
                tx.execute("DELETE FROM documents WHERE id = ?1", [id])?;
            }
            Ok(stale.len())
        })
    }

    pub fn list_documents(
        &self,
        project_id: i64,
        kind: Option<DocumentKind>,
    ) -> StoreResult<Vec<Document>> {
        let mut statement = self.conn().prepare(&format!(
            "SELECT {DOCUMENT_COLUMNS} FROM documents WHERE project_id = ?1 AND (?2 IS NULL OR kind = ?2) ORDER BY path"
        ))?;
        let rows = statement.query_map(
            params![project_id, kind.map(|k| k.as_str())],
            document_from_row,
        )?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn search_documents(
        &self,
        project_id: i64,
        query: &str,
        limit: usize,
    ) -> StoreResult<Vec<DocumentHit>> {
        let Some(expression) = fts_query(query) else {
            return Ok(Vec::new());
        };
        let mut statement = self.conn().prepare("SELECT d.id, d.project_id, d.path, d.kind, d.trust, d.title, d.size_bytes, d.content_hash, d.modified_at, d.indexed_at,
                    snippet(documents_fts, 1, '[', ']', ' … ', 24) AS snippet
             FROM documents_fts f JOIN documents d ON d.id = f.document_id
             WHERE documents_fts MATCH ?1 AND f.project_id = ?2
             ORDER BY bm25(documents_fts) LIMIT ?3")?;
        let rows = statement.query_map(params![expression, project_id, limit as i64], |row| {
            Ok(DocumentHit {
                document: document_from_row(row)?,
                snippet: row.get("snippet")?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new_project(name: &str, path: &str) -> NewProject {
        NewProject {
            name: name.into(),
            root_path: path.into(),
            ..NewProject::default()
        }
    }

    #[test]
    fn project_keys_and_slugs_stay_unique() {
        let mut store = Store::open_in_memory().expect("store");
        let a = store
            .insert_project(&new_project("Agent Runner", "/a"))
            .expect("a");
        let b = store
            .insert_project(&new_project("Agent Runner", "/b"))
            .expect("b");
        assert_eq!(a.key, "AR");
        assert_eq!(b.key, "AR2");
        assert_eq!(b.slug, "agent-runner-2");
        assert!(store.insert_project(&new_project("Dup", "/a")).is_err());
        assert_eq!(store.find_project("ar2").expect("by key").id, b.id);
    }

    #[test]
    fn resolves_project_containing_a_nested_path() {
        let mut store = Store::open_in_memory().expect("store");
        store
            .insert_project(&new_project("Outer", "/work/outer"))
            .expect("outer");
        let inner = store
            .insert_project(&new_project("Inner", "/work/outer/inner"))
            .expect("inner");
        let found = store
            .project_containing("/work/outer/inner/src/main.rs")
            .expect("query")
            .expect("found");
        assert_eq!(found.id, inner.id);
        assert!(
            store
                .project_containing("/work/outerx")
                .expect("query")
                .is_none()
        );
    }

    #[test]
    fn indexes_and_searches_documents() {
        let mut store = Store::open_in_memory().expect("store");
        let project = store
            .insert_project(&new_project("Docs", "/docs"))
            .expect("project");
        let document = NewDocument {
            path: "README.md".into(),
            kind: DocumentKind::Readme,
            trust: Trust::Repository,
            title: Some("Docs".into()),
            size_bytes: 20,
            content_hash: "h1".into(),
            modified_at: None,
            body: Some("Install with cargo and run the scheduler".into()),
        };
        assert!(
            store
                .upsert_document(project.id, &document)
                .expect("insert")
        );
        assert!(
            !store
                .upsert_document(project.id, &document)
                .expect("unchanged")
        );
        let hits = store
            .search_documents(project.id, "scheduler", 5)
            .expect("search");
        assert_eq!(hits.len(), 1);
        assert_eq!(store.prune_documents(project.id, &[]).expect("prune"), 1);
        assert!(
            store
                .search_documents(project.id, "scheduler", 5)
                .expect("search")
                .is_empty()
        );
    }

    #[test]
    fn search_queries_ignore_stopwords_unless_nothing_else_is_left() {
        assert_eq!(
            fts_query("why does the login page fail").as_deref(),
            Some("\"login\"* OR \"page\"* OR \"fail\"*")
        );
        assert_eq!(fts_query("the").as_deref(), Some("\"the\"*"));
        assert_eq!(fts_query("!"), None);
    }
}

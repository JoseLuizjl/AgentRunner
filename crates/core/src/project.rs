use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::string_enum;

string_enum! {
    pub enum OrganizationLevel {
        Lightweight => "lightweight",
        Structured => "structured",
        Full => "full",
    }
}

string_enum! {
    pub enum OperatingMode {
        Observer => "observer",
        Assisted => "assisted",
        Autonomous => "autonomous",
    }
}

string_enum! {
    pub enum ProjectState {
        Active => "active",
        Missing => "missing",
        Archived => "archived",
    }
}

string_enum! {
    pub enum ProjectProfile {
        Website => "website",
        WebApp => "web_app",
        Saas => "saas",
        Mobile => "mobile",
        Desktop => "desktop",
        Game => "game",
        GameEngine => "game_engine",
        Graphics => "graphics",
        Backend => "backend",
        Api => "api",
        Cli => "cli",
        Library => "library",
        AiMl => "ai_ml",
        Embedded => "embedded",
        Custom => "custom",
    }
}

string_enum! {
    pub enum ComponentKind {
        Repository => "repository",
        Worktree => "worktree",
        Package => "package",
        Documentation => "documentation",
    }
}

string_enum! {
    pub enum DocumentKind {
        Readme => "readme",
        Instructions => "instructions",
        Contributing => "contributing",
        Architecture => "architecture",
        Decision => "decision",
        Guide => "guide",
        Roadmap => "roadmap",
        Specification => "specification",
        Prompt => "prompt",
        Skill => "skill",
        Changelog => "changelog",
        Document => "document",
    }
}

string_enum! {
    pub enum Trust {
        User => "user",
        Repository => "repository",
        External => "external",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    pub id: i64,
    pub path: String,
    pub name: String,
    pub max_depth: u32,
    pub exclusions: Vec<String>,
    pub created_at: DateTime<Utc>,
    pub last_scanned_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub id: i64,
    pub slug: String,
    pub key: String,
    pub name: String,
    pub root_path: String,
    pub workspace_id: Option<i64>,
    pub description: Option<String>,
    pub profiles: Vec<ProjectProfile>,
    pub stack: Vec<String>,
    pub org_level: OrganizationLevel,
    pub mode: OperatingMode,
    pub state: ProjectState,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub last_scanned_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Component {
    pub id: i64,
    pub project_id: i64,
    pub path: String,
    pub name: String,
    pub kind: ComponentKind,
    pub stack: Vec<String>,
    pub vcs_remote: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Document {
    pub id: i64,
    pub project_id: i64,
    pub path: String,
    pub kind: DocumentKind,
    pub trust: Trust,
    pub title: Option<String>,
    pub size_bytes: u64,
    pub content_hash: String,
    pub modified_at: Option<DateTime<Utc>>,
    pub indexed_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Milestone {
    pub id: i64,
    pub project_id: i64,
    pub key: String,
    pub title: String,
    pub description: Option<String>,
    pub position: i64,
    pub status: String,
    pub source_ref: Option<String>,
    pub created_at: DateTime<Utc>,
}

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::string_enum;

string_enum! {
    pub enum MemoryKind {
        Working => "working",
        Episodic => "episodic",
        Semantic => "semantic",
        Procedural => "procedural",
        Architectural => "architectural",
        Failure => "failure",
        Research => "research",
        Project => "project",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Provenance {
    pub origin: String,
    pub reference: Option<String>,
    pub session_id: Option<String>,
    pub run_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Memory {
    pub id: i64,
    pub project_id: i64,
    pub kind: MemoryKind,
    pub title: String,
    pub body: String,
    pub tags: Vec<String>,
    pub provenance: Provenance,
    pub task_id: Option<i64>,
    pub content_hash: String,
    pub stale: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

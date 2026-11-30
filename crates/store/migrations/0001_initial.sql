CREATE TABLE workspaces (
    id INTEGER PRIMARY KEY,
    path TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    max_depth INTEGER NOT NULL DEFAULT 4 CHECK (max_depth BETWEEN 1 AND 12),
    exclusions TEXT NOT NULL DEFAULT '[]',
    created_at TEXT NOT NULL,
    last_scanned_at TEXT
);

CREATE TABLE projects (
    id INTEGER PRIMARY KEY,
    slug TEXT NOT NULL UNIQUE,
    key TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    root_path TEXT NOT NULL UNIQUE,
    workspace_id INTEGER REFERENCES workspaces(id) ON DELETE SET NULL,
    description TEXT,
    profiles TEXT NOT NULL DEFAULT '[]',
    stack TEXT NOT NULL DEFAULT '[]',
    org_level TEXT NOT NULL DEFAULT 'lightweight',
    mode TEXT NOT NULL DEFAULT 'observer',
    state TEXT NOT NULL DEFAULT 'active',
    next_task_seq INTEGER NOT NULL DEFAULT 1,
    next_feature_seq INTEGER NOT NULL DEFAULT 1,
    next_milestone_seq INTEGER NOT NULL DEFAULT 1,
    next_requirement_seq INTEGER NOT NULL DEFAULT 1,
    trusted_config_hash TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    last_scanned_at TEXT
);

CREATE TABLE components (
    id INTEGER PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    name TEXT NOT NULL,
    kind TEXT NOT NULL,
    stack TEXT NOT NULL DEFAULT '[]',
    vcs_remote TEXT,
    UNIQUE (project_id, path)
);

CREATE TABLE documents (
    id INTEGER PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    kind TEXT NOT NULL,
    trust TEXT NOT NULL,
    title TEXT,
    size_bytes INTEGER NOT NULL DEFAULT 0,
    content_hash TEXT NOT NULL,
    modified_at TEXT,
    indexed_at TEXT NOT NULL,
    UNIQUE (project_id, path)
);

CREATE VIRTUAL TABLE documents_fts USING fts5(
    title,
    body,
    document_id UNINDEXED,
    project_id UNINDEXED,
    tokenize = 'porter unicode61'
);

CREATE TABLE milestones (
    id INTEGER PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    key TEXT NOT NULL,
    title TEXT NOT NULL,
    description TEXT,
    position INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL DEFAULT 'open',
    source_ref TEXT,
    created_at TEXT NOT NULL,
    UNIQUE (project_id, key)
);

CREATE TABLE features (
    id INTEGER PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    key TEXT NOT NULL,
    title TEXT NOT NULL,
    description TEXT,
    maturity TEXT NOT NULL DEFAULT 'planned',
    milestone_id INTEGER REFERENCES milestones(id) ON DELETE SET NULL,
    source_ref TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (project_id, key)
);

CREATE TABLE feature_evidence (
    id INTEGER PRIMARY KEY,
    feature_id INTEGER NOT NULL REFERENCES features(id) ON DELETE CASCADE,
    maturity TEXT NOT NULL,
    kind TEXT NOT NULL,
    detail TEXT NOT NULL,
    verification_id INTEGER REFERENCES verifications(id) ON DELETE SET NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE requirements (
    id INTEGER PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    key TEXT NOT NULL,
    title TEXT NOT NULL,
    body TEXT,
    status TEXT NOT NULL DEFAULT 'proposed',
    feature_id INTEGER REFERENCES features(id) ON DELETE SET NULL,
    source_ref TEXT,
    content_hash TEXT NOT NULL,
    created_at TEXT NOT NULL,
    UNIQUE (project_id, key)
);

CREATE TABLE tasks (
    id INTEGER PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    key TEXT NOT NULL,
    title TEXT NOT NULL,
    description TEXT,
    kind TEXT NOT NULL DEFAULT 'task',
    priority TEXT NOT NULL DEFAULT 'medium',
    status TEXT NOT NULL DEFAULT 'pending',
    feature_id INTEGER REFERENCES features(id) ON DELETE SET NULL,
    milestone_id INTEGER REFERENCES milestones(id) ON DELETE SET NULL,
    parent_id INTEGER REFERENCES tasks(id) ON DELETE SET NULL,
    labels TEXT NOT NULL DEFAULT '[]',
    acceptance_criteria TEXT NOT NULL DEFAULT '[]',
    source_refs TEXT NOT NULL DEFAULT '[]',
    source_hash TEXT,
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    max_attempts INTEGER NOT NULL DEFAULT 3 CHECK (max_attempts >= 1),
    not_before TEXT,
    blocked_reason TEXT,
    lease_owner TEXT,
    lease_expires_at TEXT,
    completion_source TEXT,
    position INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    completed_at TEXT,
    UNIQUE (project_id, key)
);

CREATE INDEX tasks_project_status ON tasks (project_id, status);
CREATE INDEX tasks_source_hash ON tasks (project_id, source_hash);

CREATE TABLE task_dependencies (
    task_id INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    depends_on_id INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    PRIMARY KEY (task_id, depends_on_id),
    CHECK (task_id <> depends_on_id)
);

CREATE INDEX task_dependencies_reverse ON task_dependencies (depends_on_id);

CREATE TABLE task_history (
    id INTEGER PRIMARY KEY,
    task_id INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    from_status TEXT,
    to_status TEXT NOT NULL,
    reason TEXT,
    actor TEXT NOT NULL,
    run_id TEXT,
    created_at TEXT NOT NULL
);

CREATE INDEX task_history_task ON task_history (task_id, id);

CREATE TABLE runs (
    id TEXT PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    provider TEXT NOT NULL,
    status TEXT NOT NULL,
    workflow TEXT NOT NULL DEFAULT 'default',
    scope TEXT NOT NULL DEFAULT '{}',
    budget TEXT NOT NULL DEFAULT '{}',
    allow_provider_fallback INTEGER NOT NULL DEFAULT 0,
    iterations INTEGER NOT NULL DEFAULT 0,
    tasks_completed INTEGER NOT NULL DEFAULT 0,
    consecutive_no_progress INTEGER NOT NULL DEFAULT 0,
    owner_pid INTEGER,
    heartbeat_at TEXT,
    resume_at TEXT,
    wait_reason TEXT,
    stop_requested INTEGER NOT NULL DEFAULT 0,
    pause_requested INTEGER NOT NULL DEFAULT 0,
    exit_reason TEXT,
    created_at TEXT NOT NULL,
    started_at TEXT,
    ended_at TEXT
);

CREATE INDEX runs_status ON runs (status);
CREATE INDEX runs_project ON runs (project_id, created_at);

CREATE TABLE sessions (
    id TEXT PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    run_id TEXT REFERENCES runs(id) ON DELETE SET NULL,
    task_id INTEGER REFERENCES tasks(id) ON DELETE SET NULL,
    provider TEXT NOT NULL,
    model TEXT,
    native_session_id TEXT,
    origin TEXT NOT NULL,
    objective TEXT,
    status TEXT NOT NULL,
    exit_reason TEXT,
    attempt INTEGER NOT NULL DEFAULT 1,
    started_at TEXT NOT NULL,
    ended_at TEXT,
    input_tokens INTEGER,
    output_tokens INTEGER,
    cache_read_tokens INTEGER,
    cache_write_tokens INTEGER,
    cost_usd REAL,
    usage_source TEXT NOT NULL DEFAULT 'unavailable',
    log_path TEXT,
    files_changed TEXT NOT NULL DEFAULT '[]',
    summary TEXT
);

CREATE INDEX sessions_project ON sessions (project_id, started_at);
CREATE INDEX sessions_native ON sessions (provider, native_session_id);

CREATE TABLE events (
    id INTEGER PRIMARY KEY,
    project_id INTEGER REFERENCES projects(id) ON DELETE CASCADE,
    run_id TEXT,
    session_id TEXT,
    task_id INTEGER,
    kind TEXT NOT NULL,
    message TEXT NOT NULL,
    payload TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL
);

CREATE INDEX events_project ON events (project_id, id);
CREATE INDEX events_run ON events (run_id, id);

CREATE TABLE verifications (
    id INTEGER PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    task_id INTEGER REFERENCES tasks(id) ON DELETE SET NULL,
    run_id TEXT,
    session_id TEXT,
    gate TEXT NOT NULL,
    command TEXT NOT NULL,
    exit_code INTEGER,
    passed INTEGER NOT NULL,
    output_excerpt TEXT NOT NULL DEFAULT '',
    duration_ms INTEGER NOT NULL DEFAULT 0,
    revision TEXT,
    environment TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL
);

CREATE INDEX verifications_task ON verifications (task_id, id);

CREATE TABLE checkpoints (
    id INTEGER PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    run_id TEXT,
    task_id INTEGER REFERENCES tasks(id) ON DELETE SET NULL,
    session_id TEXT,
    summary TEXT NOT NULL,
    git_head TEXT,
    git_dirty INTEGER NOT NULL DEFAULT 0,
    data TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL
);

CREATE INDEX checkpoints_project ON checkpoints (project_id, id);

CREATE TABLE memories (
    id INTEGER PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    title TEXT NOT NULL,
    body TEXT NOT NULL,
    tags TEXT NOT NULL DEFAULT '[]',
    provenance TEXT NOT NULL DEFAULT '{}',
    task_id INTEGER REFERENCES tasks(id) ON DELETE SET NULL,
    content_hash TEXT NOT NULL,
    stale INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (project_id, content_hash)
);

CREATE VIRTUAL TABLE memories_fts USING fts5(
    title,
    body,
    tags,
    content = 'memories',
    content_rowid = 'id',
    tokenize = 'porter unicode61'
);

CREATE TRIGGER memories_ai AFTER INSERT ON memories BEGIN
    INSERT INTO memories_fts (rowid, title, body, tags) VALUES (new.id, new.title, new.body, new.tags);
END;

CREATE TRIGGER memories_ad AFTER DELETE ON memories BEGIN
    INSERT INTO memories_fts (memories_fts, rowid, title, body, tags) VALUES ('delete', old.id, old.title, old.body, old.tags);
END;

CREATE TRIGGER memories_au AFTER UPDATE ON memories BEGIN
    INSERT INTO memories_fts (memories_fts, rowid, title, body, tags) VALUES ('delete', old.id, old.title, old.body, old.tags);
    INSERT INTO memories_fts (rowid, title, body, tags) VALUES (new.id, new.title, new.body, new.tags);
END;

CREATE TABLE prompts (
    id INTEGER PRIMARY KEY,
    project_id INTEGER REFERENCES projects(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    category TEXT NOT NULL DEFAULT 'general',
    created_at TEXT NOT NULL
);

CREATE UNIQUE INDEX prompts_name ON prompts (COALESCE(project_id, 0), name);

CREATE TABLE prompt_versions (
    id INTEGER PRIMARY KEY,
    prompt_id INTEGER NOT NULL REFERENCES prompts(id) ON DELETE CASCADE,
    version INTEGER NOT NULL,
    body TEXT NOT NULL,
    content_hash TEXT NOT NULL,
    source_path TEXT,
    note TEXT,
    created_at TEXT NOT NULL,
    UNIQUE (prompt_id, version)
);

CREATE TABLE provider_state (
    provider TEXT PRIMARY KEY,
    status TEXT NOT NULL,
    reason TEXT,
    resume_at TEXT,
    consecutive_failures INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT NOT NULL
);

CREATE TABLE github_cache (
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    payload TEXT NOT NULL,
    fetched_at TEXT NOT NULL,
    PRIMARY KEY (project_id, kind)
);

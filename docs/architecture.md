# Architecture

Agent Runner is a modular monolith: one binary, a set of Rust crates with one-directional dependencies, and a SQLite database as the single source of truth.

```
apps/cli (agent-runner binary: CLI, daemon, MCP server, hook handler, dashboard command)
  ├── crates/server     loopback HTTP API + embedded dashboard (axum)
  ├── crates/engine     application services
  │     registry · organizer · spec compiler · run loop · verification
  │     context packets · knowledge · workflows · export · github
  ├── crates/providers  agent adapters (Claude Code, Codex, command), event parsing, failure classification
  ├── crates/discovery  project, component, document and instruction discovery
  ├── crates/git        git CLI wrapper
  ├── crates/store      SQLite persistence, migrations, leases, FTS5 search
  ├── crates/config     paths, config.toml, .agent-runner/project.toml
  ├── crates/process    child processes: timeouts, bounded capture, cancellation, tree termination, detaching
  └── crates/core       domain model and algorithms, no I/O
apps/dashboard          React + TypeScript + Vite
```

## Principles

- **State outside the conversation.** Every step of a run is a persisted transition: task status changes go through a validated state machine with history, runs carry heartbeats, tasks carry leases, and checkpoints, verifications, sessions and events are rows. A crashed process loses at most the current attempt.
- **Deterministic where possible.** Discovery, scheduling (dependency graph, ranking, critical path), verification, context assembly, Markdown import, GitHub sync and analytics never call a model. Models are used only for the work itself and, optionally, for decomposing unstructured specifications.
- **Evidence over claims.** Agent reports are parsed but never sufficient on their own; completion depends on observed changes and trusted verification commands.
- **Single binary.** The CLI, daemon, background workers, MCP server and dashboard server are the same executable, which keeps installation and versioning simple.

## Key decisions

| Decision | Reasoning | Alternatives considered |
|---|---|---|
| rusqlite (bundled SQLite with FTS5) | Synchronous, local, no compile-time database; WAL plus busy timeouts handle the CLI, daemon and workers sharing one file. | SQLx (async, heavier, compile-time checks not needed here). |
| Own graph algorithms | Cycle detection, topological order and critical path in about 150 iterative lines, tested on 20,000-node chains. | petgraph. |
| SQLite as the coordination channel | Stop and pause requests, queued runs and heartbeats are rows, so commands work whether or not the daemon runs, and nothing is lost when a process dies. | Named pipes or Unix sockets. |
| Agent CLIs instead of model APIs | Uses each user's existing sign-in and plan, inherits each agent's tooling and sandboxing, and avoids hidden costs. | Direct API calls. |
| Hand-written MCP stdio server | The required protocol surface (initialize, tools/list, tools/call, ping) is small; validated against Claude Code. | An SDK crate. |
| Periodic document re-indexing | Hash-based re-indexing every ten minutes is cheap and reliable; recursive file watching hits inotify limits on large trees. | notify-based watching. |
| Read-only dashboard API | No write endpoints means no CSRF surface and no way for another local web page to change data. | Authenticated write endpoints. |

## Data model

Workspaces contain projects. Projects own components (repositories, worktrees, packages), documents (with a full-text index), milestones, features with maturity evidence, requirements, tasks with dependencies and history, prompts with versions, memories (full-text indexed, deduplicated by normalized hash), runs, sessions, events, verifications, checkpoints and cached GitHub data. Deleting a project cascades to all of it. The schema is versioned with `PRAGMA user_version` and forward-only migrations.

## Concurrency

- A task lease is taken with a conditional update inside an immediate transaction; only one run can hold a task.
- A run is claimed the same way; a run whose heartbeat is older than two minutes can be reclaimed after a crash.
- The daemon holds an exclusive lock file for its lifetime and reaps the worker processes it starts.
- First-time database creation is safe when several processes open the same new file at once.

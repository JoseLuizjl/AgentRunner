# Architecture

Agent Runner is one binary built from a handful of Rust crates, with a SQLite database as the single source of truth. The CLI, the daemon, background run workers, the MCP server and the dashboard server are all the same executable started with different subcommands.

```
apps/cli         the agent-runner binary: CLI, daemon, workers, MCP server, hooks, dashboard command
apps/dashboard   React + TypeScript + Vite, embedded into the binary at build time
crates/server    loopback HTTP API and static assets (axum)
crates/engine    registry, organizer, spec import, run loop, verification, context, knowledge, export, GitHub
crates/providers agent adapters, event parsing and failure classification
crates/discovery project, component, document and instruction discovery
crates/git       git CLI wrapper
crates/store     SQLite persistence, migrations, leases, full-text search
crates/config    paths, config.toml and project.toml
crates/process   child processes with timeouts, bounded output, cancellation and detaching
crates/core      domain types and algorithms, no I/O
```

Dependencies point downward: `core` depends on nothing, `store`, `config`, `process`, `git`, `discovery` and `providers` build on it, `engine` combines them, and `server` and the CLI sit on top.

## Design choices

All state lives outside the agent. Task status changes go through a state machine and are recorded in history, runs have heartbeats, tasks have leases, and checkpoints, verifications, sessions and events are rows in the database. A process that crashes loses at most the session it was running.

Anything that doesn't need judgment is deterministic: discovery, scheduling, verification, context assembly, Markdown import and GitHub sync never call a model. Models do the work itself and, when you ask for it, break unstructured specifications into tasks.

An agent's report is input, not proof. Completion depends on the repository actually changing and on the trusted verification commands passing.

Agents are driven through their own CLIs rather than model APIs. That way each user's existing sign-in and plan apply, the agents keep their own tooling and sandboxes, and there are no hidden costs.

Some narrower decisions:

- rusqlite with bundled SQLite and FTS5, rather than an async ORM. Access is local and synchronous; WAL mode and busy timeouts let the CLI, daemon and workers share one file.
- The database doubles as the coordination channel. Stop and pause requests, queued runs and heartbeats are rows, so commands work whether or not the daemon is running and nothing is lost when a process dies.
- Graph algorithms (cycle detection, topological order, critical path) are about 150 lines of iterative code, tested on 20,000-node chains, instead of a graph library.
- The MCP server is hand-written; the protocol surface it needs (initialize, list and call tools, ping) is small.
- Documents are re-indexed by content hash every ten minutes instead of watching the file system, which avoids watcher limits on large trees.
- The dashboard API has no write endpoints, so there is nothing for a malicious local web page to trigger.

## Data model

Workspaces contain projects. A project owns its components (repositories, worktrees, packages), indexed documents, milestones, features with maturity evidence, requirements, tasks with dependencies and history, versioned prompts, memories, runs, sessions, events, verifications, checkpoints and cached GitHub data. Removing a project removes all of it. The schema version is kept in `PRAGMA user_version` and migrations only move forward.

## Concurrency

Task leases and run claims are taken with conditional updates inside immediate transactions, so only one run can hold a task and only one process can drive a run. A run whose heartbeat is more than two minutes old can be taken over after a crash. The daemon holds a lock file while it runs and reaps the workers it starts. Creating the database is safe when several processes open a new file at the same time.

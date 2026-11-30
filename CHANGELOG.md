# Changelog

All notable changes are documented here. The project follows [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- Project registry: workspaces, marker-based project discovery, nested repository and worktree grouping, documentation and agent instruction indexing.
- Project organizer: tasks with dependencies, priorities, acceptance criteria and history; features with maturity evidence; milestones; versioned prompts; portable exports.
- Specification compiler: deterministic Markdown import with source references and incremental re-import; optional agent-assisted decomposition in read-only sessions.
- Autonomous runs with Claude Code, Codex and command-based agents: leases, heartbeats, context packets, independent verification, retries with failure memory, usage-limit waiting, crash recovery, budgets and no-progress detection.
- Mode commands (`build`, `fix`, `design`, `review`, ...) for single requests.
- Background daemon with run pickup, recovery and automatic startup on Windows and Linux.
- Native memory with full-text search, provenance and staleness; progressive context retrieval and session handoff.
- MCP server, Claude Code session hooks, reversible integration installer and project bootstrap prompt.
- Read-only GitHub sync through the GitHub CLI and local repository views.
- Optional local dashboard with light and dark themes.

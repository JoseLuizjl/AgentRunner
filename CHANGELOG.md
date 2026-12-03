# Changelog

Notable changes to Agent Runner. The project follows [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- Project registry: workspaces, marker-based project discovery, nested repository and worktree grouping, documentation and agent instruction indexing.
- Project organizer: tasks with dependencies, priorities, acceptance criteria and history; features with maturity evidence; milestones; versioned prompts; portable exports.
- Specification compiler: deterministic Markdown import with source references and incremental re-import; optional agent-assisted decomposition in read-only sessions.
- Autonomous runs with Claude Code, Codex and command-based agents: leases, heartbeats, context packets, independent verification, retries with failure memory, usage-limit waiting, crash recovery, budgets and no-progress detection.
- Tasks that make progress but don't finish in one session continue in a new session instead of failing, with a summary of the earlier work in the prompt.
- The daemon resumes runs interrupted by a crash or reboot, with a limit on automatic resumes that make no progress.
- Mode commands (`build`, `fix`, `design`, `review`, ...) for single requests.
- Background daemon with run pickup, recovery and automatic startup on Windows and Linux.
- Native memory with full-text search, provenance and staleness; progressive context retrieval and session handoff.
- MCP server, Claude Code session hooks, reversible integration installer and project bootstrap prompt.
- Read-only GitHub sync through the GitHub CLI and local repository views.
- Optional local dashboard with light and dark themes.

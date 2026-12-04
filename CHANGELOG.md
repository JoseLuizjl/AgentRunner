# Changelog

Notable changes to Agent Runner. The project follows [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Changed

- Isolated runs no longer create `agent-runner/*` branches. Verified tasks are committed to one branch named after the repository's conventions (or `--branch NAME`), and unfinished work is kept under hidden `refs/agent-runner/` refs. Changes left in a worktree are saved before it is reused.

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
- Antigravity (`agy`) as a built-in provider.
- Isolated runs in Agent Runner's own git worktrees (`start --isolate`), merging verified tasks into an `agent-runner/integration` branch, and parallel runs (`start --parallel N`).
- Independent review: a second agent can review each verified change and send it back with findings.
- Import of task tables from roadmaps and of PDF specifications; CMake build and test detection.
- Optional semantic memory search with a local embedding model through Ollama.
- Commands: `setup`, `new`, `scan`, `analyze`, `simulate`, `maintain`, `workflow`, `release` and `instructions`.

### Fixed

- Passing verification on an untouched repository no longer completes a task as verified.
- Codex token usage no longer counts cached input and reasoning tokens twice.
- Sessions of crashed runs are closed instead of staying "running".

# Changelog

Notable changes to Agent Runner. The project follows [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Changed

- New logo, used for the dashboard favicon and sidebar and at the top of the README.

- Isolated runs no longer create `agent-runner/*` branches. Verified tasks are committed to one branch named after the repository's conventions (or `--branch NAME`), and unfinished work is kept under hidden `refs/agent-runner/` refs. Changes left in a worktree are saved before it is reused.

- Build and test gates are skipped when a session changed only documentation. Prompts no longer tell the agent to run every gate itself; Agent Runner runs them after the session.
- Blocked tasks record a blocker kind. Blockers caused by the agent's own environment are checked by running verification outside the agent, blocked sessions that changed files count as progress, and a run stops after two tasks in a row hit the same environment blocker.

- Project configuration is stored in Agent Runner's config directory (`projects/<slug>.toml`) instead of `.agent-runner/project.toml` in the repository. An existing repository file is still used and still needs approval; `init --in-repo` creates one. New `project config [--edit]` command; `project config --move-out` moves an approved repository file out.

- Usage totals show new input, output and cached input reads separately instead of one combined number. Claude Code transcripts no longer count a response's usage once per content block.
- Codex sessions can call Agent Runner's MCP tools when an `agent-runner mcp serve` server is configured in Codex (session-only approval override). `doctor` explains Codex sandbox settings that block credentials or network access inside sessions.
- Task prompts are shorter and no longer describe the project or repeat other tasks' blockers and checkpoints, which led agents to report the same blocker for unrelated tasks. `runs.context` (or `[execution] context` per project) set to `minimal` leaves out everything except earlier attempts and source references.

- Session pages show the agent's messages, commands with their output and exit code, tool calls, edits and errors as a live timeline that continues after a refresh. Agent activity is redacted before it is stored and no longer crowds run and task events out of activity feeds. Sessions recorded before this version have no command output.

- Task prompts name only the instruction files the provider doesn't read on its own, following Claude Code's, Codex's and Antigravity's documented loading rules, instead of listing every one. `context instructions` and the dashboard's Knowledge > Instructions tab show which files each provider reads, and discovery now finds `AGENTS.override.md`, `.claude/CLAUDE.md` and `.claude/rules/*.md`.

- The task board and roadmap no longer break on long titles or blocker messages or push the page wider than the window. Board cards show priority, milestone, labels and the blocker; the roadmap puts details under each title and can be filtered, expanded or collapsed, and marks the critical path. Tasks can be sorted by priority, update time or key.

### Added

- Runs have an execution mode. `native` sends only the task, continuation state and result block; `task` is the previous prompt; `managed` also requires approved verification commands, an explicit completion report and a review of every change. Single requests such as `fix` default to `native` and `start` to `task`; choose with `--run-mode`, `execution.mode`, `runs.mode` or the dashboard's start dialog.
- The instructions view (`agent-runner context instructions` and Knowledge > Instructions) lists skills with whether the provider finds them, CONTRIBUTING files, and folders where `AGENTS.md` and `CLAUDE.md` differ.
- Projects can be archived and restored with `agent-runner project archive` and `project restore` or from the dashboard, which can also remove a project after its slug is typed. Archived projects keep their data, can't start runs and are skipped by the daemon; archiving and removal wait for the project's runs to finish.
- Projects can be added and renamed, and milestones created and edited, from the dashboard; tasks can be moved between milestones from their edit form. `agent-runner milestone edit` changes a milestone's title or description.
- Session pages and `agent-runner session diff` show the changes a task session made, per file, from Git trees recorded when it started and ended.
- Runs can be started and resumed from the dashboard. The start dialog chooses the agent, the tasks or milestone, a task limit and an isolated worktree, and runs `agent-runner start --detach` with those options.
- The dashboard can create and edit tasks, mark them blocked, reopen or cancel them, and pause or stop runs. Writes need the session cookie, a custom request header and a same-origin request, and can't change a task an agent holds.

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

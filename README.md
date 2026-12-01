# Agent Runner

Agent Runner keeps your software projects organized and lets existing coding agents (Claude Code, Codex, or any command-line agent) work through them task by task, with progress, memory and verification evidence that live outside any single chat session.

It is local-first and CLI-first. Your projects, tasks, memory and session history stay in a SQLite database on your machine. An optional local dashboard shows the same data in a browser.

## What problem it solves

Coding agents are good at one task at a time, but they forget everything between sessions and they report their own success. Long projects turn into a loop of "continue", "finish the next phase", "you said it was done but the tests fail".

Agent Runner replaces that loop with a persistent, verifiable unit of work: the task.

- Tasks have dependencies, priorities and acceptance criteria. A deterministic scheduler picks the next one.
- Each task runs in a fresh agent session with a compact, token-budgeted context packet: the task, prerequisites, earlier failures and relevant project memory.
- When the agent finishes, Agent Runner inspects the repository changes and runs your trusted verification commands itself; with verification configured, a task completes only when they pass. Projects without verification commands fall back to the agent's own report, recorded separately as `agent_reported` (see [how a task completes](docs/autonomous-runs.md#how-a-task-completes)).
- Failures are retried with the failure output in the next prompt. Usage limits pause the run until the provider resets, without consuming attempts. Crashes are recovered from durable state.

## What it is not

Agent Runner is not a model, a chatbot, an IDE or a replacement for your coding agent. It does not call model APIs directly and never switches you to a paid API. It runs the agent CLIs you already have, with their own authentication.

## Status

Agent Runner is early software (0.1, unreleased). The core workflow is implemented and tested on Windows and Linux; see [Known limitations](#known-limitations).

| Provider | Status |
|---|---|
| Claude Code | Supported. Validated end to end: autonomous runs, MCP server, session hooks. |
| OpenAI Codex | Supported. Validated end to end: an autonomous run completed and verified a task with Codex 0.172.0; MCP registration through `codex mcp add`. |
| Any CLI agent | Supported through the command adapter (`[providers.<name>] kind = "command"`). |
| Gemini CLI, OpenCode, Aider, Cursor CLI, Grok, Antigravity | Not validated. Use them through the command adapter for now. |

macOS is untested.

## Installation

Prebuilt binaries are not published yet. Build from source with a recent stable Rust toolchain (1.88 or newer):

```sh
git clone https://github.com/JoseLuizjl/AgentRunner.git
cd AgentRunner
# Optional: build the dashboard so it is embedded in the binary
(cd apps/dashboard && npm ci && npm run build)
cargo install --path apps/cli --locked
agent-runner doctor
```

`agent-runner doctor` reports the data directory, database health, git, the GitHub CLI and which coding agents are installed and signed in.

## Quick start

Organize an existing project without any AI:

```sh
cd path/to/project
agent-runner init                       # register, detect stack and verification commands
agent-runner task add "Add password reset" -a "Reset link expires after 1 hour"
agent-runner task add "Email templates" --depends-on PRJ-1
agent-runner task next
agent-runner task done PRJ-1 --verify   # runs the trusted verification commands first
```

Import an existing plan instead of typing tasks:

```sh
agent-runner plan --import ROADMAP.md            # preview
agent-runner plan --import ROADMAP.md --apply    # create milestones, tasks, dependencies
agent-runner plan --prompt SPEC.md --agent claude --apply   # let an agent decompose unstructured text (read-only)
```

Let an agent work through the backlog:

```sh
agent-runner start --provider claude      # foreground; Ctrl+C leaves the run recoverable
agent-runner start --provider codex --detach
agent-runner status
agent-runner stop
```

Handle one request without planning overhead:

```sh
agent-runner fix "Startup crashes when the config file is missing"
agent-runner review "Error handling in the sync module"
```

Open the dashboard:

```sh
agent-runner dashboard
```

## How it works

| Concept | What it means |
|---|---|
| Workspace | A folder of projects. `agent-runner workspace add ~/code` discovers projects by their markers and groups nested repositories and worktrees. |
| Project | One product, possibly several repositories. Each has its own tasks, memory and sessions. |
| Task | A unit of work with status, priority, dependencies, acceptance criteria, attempts and evidence. |
| Run | An authorized autonomous execution over a scope of tasks, with budgets. Runs survive the terminal that started them. |
| Session | One agent invocation, with its log, token usage when reported, changed files and outcome. |
| Verification | Commands from `.agent-runner/project.toml` that decide whether work is done. They only run after you approve the file's exact content (`agent-runner project trust`, then `--yes`). |
| Memory | Decisions, procedures, failures and research stored per project with provenance, searchable with full-text search. |

Agent Runner supports three ways of working:

- **Observer**: register projects and track work you or your agents do manually.
- **Assisted**: install the integration so Claude Code or Codex can read tasks, memory and context through MCP, and Claude Code sessions are recorded through hooks.
- **Autonomous**: `agent-runner start` works through the backlog until the scope is done, a budget is reached, or a human decision is needed.

## Documentation

- [Concepts and autonomous runs](docs/autonomous-runs.md)
- [Configuration](docs/configuration.md)
- [CLI reference](docs/cli.md)
- [Providers](docs/providers.md)
- [Agent integrations (MCP, hooks)](docs/integrations.md)
- [Dashboard](docs/dashboard.md)
- [Architecture](docs/architecture.md)
- [Security model](docs/security.md)
- [Troubleshooting](docs/troubleshooting.md)

## Known limitations

- No prebuilt releases or package-manager installers yet.
- Parallel runs across git worktrees and specialized multi-agent roles are not implemented; runs execute one task at a time.
- Synthetic user testing (user simulation) is not implemented.
- PDF specifications are not parsed; convert them to Markdown first.
- Memory search is full-text (SQLite FTS5); there is no semantic or embedding search.
- The daemon re-indexes documentation periodically rather than watching files.
- Codex has no documented way to report remaining quota; usage-limit reset times are used only when the provider states them.
- Commands from the original design that do not exist yet: `setup`, `new`, `scan`, `analyze`, `simulate`, `maintain`, `release`, `workflow`, `instructions`.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Security issues: see [SECURITY.md](SECURITY.md).

## License

[MIT](LICENSE)

# Configuration

## Where data lives

`agent-runner data paths` prints the locations. By default they follow the operating system's conventions (for example `%LOCALAPPDATA%\AgentRunner\data` on Windows and `~/.local/share/agentrunner` on Linux). Set `AGENT_RUNNER_HOME` to keep everything under one directory, which is also how the test suite isolates itself.

```
<data>/database/agent-runner.db   SQLite database (projects, tasks, runs, sessions, memory, events)
<data>/sessions/                  per-attempt prompts and redacted agent logs
<data>/logs/                      daemon and background worker logs
<data>/backups/                   agent-runner data backup output
<data>/reports/                   agent-runner export output
<config>/config.toml              global configuration
```

`agent-runner data backup` writes a consistent copy of the database (`VACUUM INTO`). `agent-runner data check` runs an integrity check.

## Global configuration: config.toml

Every key is optional. Unknown keys are rejected so typos do not go unnoticed.

```toml
default_provider = "claude"

[runs]
max_iterations = 50               # agent sessions per run
max_consecutive_no_progress = 3
session_timeout_minutes = 60
allow_provider_fallback = false
fallback_providers = ["codex"]
max_usage_limit_waits = 6
auto_resume_after_restart = false

[dashboard]
host = "127.0.0.1"                # only loopback addresses are accepted
port = 43871

[providers.claude]
permission_mode = "acceptEdits"   # passed to --permission-mode
model = "..."                     # optional
extra_args = []

[providers.codex]
sandbox = "workspace-write"       # passed to --sandbox

[providers.local-agent]           # any other CLI agent
kind = "command"
command = "my-agent"
args = ["--message-file", "{prompt_file}", "--cwd", "{cwd}"]
```

For command providers, `{prompt_file}`, `{prompt}` and `{cwd}` are substituted in `args`. When neither prompt placeholder is used, the prompt is written to the agent's standard input. The process exit code decides success, and the last lines of output are treated as the final message, so a command agent can print the same `agent-runner-result` block as built-in providers.

## Project configuration: .agent-runner/project.toml

`agent-runner init` writes this file with verification commands detected from the stack (Cargo, npm/pnpm/yarn/bun scripts, pytest, Go, .NET, Gradle) and trusts it.

```toml
[project]
name = "Storefront"
profiles = ["web_app"]

[execution]
provider = "codex"            # default provider for this project
max_attempts = 3
require_changes = false
commit_after_task = false     # commit task-owned files after verified completion
allow_dirty_start = true

[[verify]]
name = "test"
run = "cargo test --workspace"
timeout_minutes = 30
required = true

[[verify]]
name = "lint"
run = "cargo clippy --workspace --all-targets"
required = false              # reported, but does not block completion
```

### Trust

Verification commands are shell commands from a file that lives in the repository, so a cloned project could contain anything. Agent Runner stores a hash of the file's content when you trust it and refuses to run its commands after any change:

Read `.agent-runner/project.toml` before trusting it; `project trust` records the current content as trusted immediately.

```sh
agent-runner project trust          # trust the file as it is now
agent-runner project trust --revoke
```

`init` trusts the files it writes itself. Runs stop with `permission_required` when the configuration is untrusted.

## Project settings

```sh
agent-runner project set --mode assisted --level structured --profile web_app --profile api
```

- `mode`: `observer`, `assisted` or `autonomous`. Assisted and autonomous projects get a compact project handoff injected into Claude Code sessions through the hook integration.
- `level`: `lightweight`, `structured` or `full`, describing how much planning structure the project uses.
- `profile`: detected from the stack and adjustable (website, web_app, saas, mobile, desktop, game, game_engine, graphics, backend, api, cli, library, ai_ml, embedded, custom).

# Configuration

## Where data lives

Run `agent-runner data paths` to see the locations on your machine. They follow the platform's conventions, for example `%LOCALAPPDATA%\AgentRunner\data` on Windows and `~/.local/share/agentrunner` on Linux. Setting `AGENT_RUNNER_HOME` puts everything under one directory instead, which is handy for experiments and is how the tests isolate themselves.

```
<data>/database/agent-runner.db   projects, tasks, runs, sessions, memory and events
<data>/sessions/                  prompts and redacted agent logs, one pair per session
<data>/logs/                      daemon and background worker logs
<data>/backups/                   output of agent-runner data backup
<data>/reports/                   output of agent-runner export
<config>/config.toml              global configuration
```

`agent-runner data backup` writes a consistent copy of the database, and `agent-runner data check` runs an integrity check.

## config.toml

Every key is optional, and unknown keys are rejected so typos don't go unnoticed. The values below are the defaults unless noted.

```toml
default_provider = "claude"             # no default; used when --provider is omitted

[runs]
mode = "task"                           # native, task or managed; unset: native for single requests, task for start
context = "standard"                    # or "minimal": see autonomous-runs.md
max_iterations = 0                      # sessions per run, 0 for no limit
max_consecutive_no_progress = 3         # sessions in a row without a completion or any change
session_timeout_minutes = 90
allow_provider_fallback = false
fallback_providers = []                 # for example ["codex"]
max_usage_limit_waits = 12              # waits without a reset time from the provider
auto_resume_after_restart = true
max_auto_resumes = 3                    # automatic resumes without progress

[dashboard]
host = "127.0.0.1"                      # loopback addresses only
port = 43871

[memory]
embeddings = "ollama"                   # off by default; enables semantic memory search
model = "all-minilm"
url = "http://127.0.0.1:11434"          # must be on this machine

[providers.claude]
permission_mode = "acceptEdits"
model = "..."                           # optional
extra_args = []

[providers.codex]
sandbox = "workspace-write"

[providers.local-agent]                 # any other CLI agent, see providers.md
kind = "command"
command = "my-agent"
args = ["--message-file", "{prompt_file}", "--cwd", "{cwd}"]
```

[Autonomous runs](autonomous-runs.md) explains how the run settings interact.

### Semantic memory search

Memory search is full-text by default. With `[memory] embeddings = "ollama"`, `memory search`, `context search` and the MCP search tools also rank memories by meaning, so "which storage engine do we use" finds a note about SQLite even though no words match. Agent Runner sends memory text to the embedding model at `url`, which has to be on this machine (127.0.0.1, localhost or ::1), stores the vectors in its database, and re-embeds a memory only when its content changes. Full-text matches are still included after the semantic ones.

You need [Ollama](https://ollama.com) running with an embedding model pulled, for example `ollama pull all-minilm`. If it isn't reachable, searches fall back to full-text results and say so.

## Project configuration

Each project has a configuration file that tells Agent Runner how to verify work and which provider to use. It lives in Agent Runner's config directory, as `projects/<project slug>.toml`, so registering and managing a project adds nothing to its repository. `agent-runner init` creates it with the build and test commands it can detect (Cargo, npm, pnpm, yarn or bun scripts, pytest, Go, .NET, Gradle, and CMake presets for your platform). Check what it found with `agent-runner project config` and change it with `agent-runner project config --edit`: a build that needs a special environment, such as a Visual Studio developer shell, usually needs the project's own build script instead.

A team that wants the configuration in version control can keep it in the repository as `.agent-runner/project.toml` (`agent-runner init --in-repo`). When that file exists it is used instead of the external one, and because it comes with the repository its commands only run after you approve its exact content with `agent-runner project trust --yes`. Projects set up before version 0.2 have this file and keep working as before. To take it out of the repository, approve it and run `agent-runner project config --move-out`; it moves to the external location unchanged and `.agent-runner/` is removed if nothing else is in it.

```toml
[project]
name = "Storefront"
profiles = ["web_app"]

[execution]
provider = "codex"            # overrides default_provider for this project
mode = "managed"              # overrides runs.mode for this project
context = "minimal"           # overrides runs.context for this project
max_attempts = 3
max_continuations = 8
require_changes = false
commit_after_task = false     # commit the task's files after verified completion
allow_dirty_start = true

[review]                      # optional: a second agent reviews each verified change
provider = "claude"

[[verify]]
name = "test"
run = "cargo test --workspace"
timeout_minutes = 30
required = true

[[verify]]
name = "lint"
run = "cargo clippy --workspace --all-targets"
required = false              # reported, but doesn't block completion
```

`verify` commands run in order from the project root, through `cmd /C` on Windows and `sh -c` elsewhere. Required ones must exit with 0 for a task to be completed.

## Trusting verification commands

Because `project.toml` comes with the repository, a project you cloned could put any command in it. Agent Runner only runs these commands after you have approved the file's exact content, and any later edit withdraws the approval:

```sh
agent-runner project trust          # show the commands and the content hash
agent-runner project trust --yes    # approve the file as it is now
agent-runner project trust --revoke
```

Files written by `init` are trusted automatically. If the file is untrusted, verification refuses to run and autonomous runs stop with `permission_required`.

## Project settings

```sh
agent-runner project set --mode assisted --level structured --profile web_app --profile api
```

The mode is `observer`, `assisted` or `autonomous`. In assisted and autonomous projects the Claude Code hook adds a short project summary to each new session; observer projects are only recorded. The level (`lightweight`, `structured` or `full`) describes how much planning structure the project uses.

Profiles are detected from the stack and can be replaced with `--profile`: `website`, `web_app`, `saas`, `mobile`, `desktop`, `game`, `game_engine`, `graphics`, `backend`, `api`, `cli`, `library`, `ai_ml`, `embedded` or `custom`.

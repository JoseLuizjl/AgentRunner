<p align="center">
  <img src="docs/assets/logo.svg" width="160" height="160" alt="Agent Runner logo">
</p>

<h1 align="center">Agent Runner</h1>

Agent Runner is a local task runner for coding agents. It stores the backlog, session history and verification results in SQLite. Claude Code, Codex, Antigravity and other command-line agents can work through the same backlog across sessions.

In task and managed modes, each task starts in a fresh session with a brief assembled from project notes, dependencies and previous attempts. If a session stops midway, the next attempt picks up from the last checkpoint.

In managed mode, Agent Runner runs the project's required checks before accepting a task. A separate session reviews each change after the checks pass.

## Installation

| Component | Build requirement |
| --- | --- |
| CLI | Rust 1.88 or later |
| Embedded dashboard (optional) | Node.js 22 or later |

```sh
git clone https://github.com/JoseLuizjl/AgentRunner.git
cd AgentRunner
(cd apps/dashboard && npm ci && npm run build)   # optional: embeds the dashboard
cargo install --path apps/cli --locked
agent-runner doctor
```

`doctor` checks the data directory, Git, the GitHub CLI and the installation and sign-in status of each provider.

The first `setup` command previews the configuration. The second selects Claude Code, registers the MCP integration and configures the daemon to start at login.

```sh
agent-runner setup --provider claude --integration claude --daemon         # preview
agent-runner setup --provider claude --integration claude --daemon --yes
```

## Quick start

The email templates task depends on the password reset task. The example assumes a project key of `PRJ` and an empty backlog.

```sh
cd path/to/project
agent-runner init
agent-runner task add "Add password reset" -a "Reset link expires after one hour"
agent-runner task add "Email templates" --depends-on PRJ-1
agent-runner task next
agent-runner task done PRJ-1 --verify
```

`init` detects build and test commands and saves them outside the repository. `agent-runner project config` lists the commands used by `--verify` and autonomous runs.

For a new project, `agent-runner new my-app --spec SPEC.md` creates a Git repository and imports the specification as a backlog. `agent-runner analyze` summarizes the current project.

### Plan imports

```sh
agent-runner plan --import ROADMAP.md           # preview
agent-runner plan --import ROADMAP.md --apply
agent-runner plan --prompt SPEC.md --agent claude --apply
```

`--import` reads checklists, tables and headings. `--prompt` starts a read-only agent session to extract tasks from prose. Both accept Markdown, plain text and PDFs with a text layer.

### Autonomous runs

```sh
agent-runner start --provider claude
agent-runner start --provider codex --detach
agent-runner status
agent-runner stop
```

A run stops when the backlog is complete, no tasks are eligible or the operator stops it. `--detach` runs the agent in the background. The daemon (`agent-runner daemon install --yes`) resumes waiting and interrupted runs after a restart.

`--isolate` keeps changes in a separate Git worktree. `--parallel 3` allows up to three independent tasks to run at once.

### One-off requests

```sh
agent-runner fix "Startup crashes when the config file is missing"
agent-runner review "Error handling in the sync module"
agent-runner simulate "Sign up and create a first project" --persona "a first-time user on a phone"
```

`simulate` runs a scenario from the specified persona's perspective and reports problems without editing the code.

## Dashboard

```sh
agent-runner dashboard
```

The dashboard listens on `127.0.0.1`. The Sessions view groups token counts, reported costs and outcomes by provider and model. It shows project activity, repository changes, memory and agent sessions. It also provides controls for editing tasks and milestones and for starting, pausing, resuming and stopping runs.

## Documentation

- [Autonomous runs](docs/autonomous-runs.md): how tasks are chosen, verified, continued and resumed
- [Configuration](docs/configuration.md): `config.toml`, `project.toml` and trusting verification commands
- [CLI reference](docs/cli.md)
- [Providers](docs/providers.md): Claude Code, Codex and other CLI agents
- [Agent integrations](docs/integrations.md): MCP server and Claude Code hooks
- [Dashboard](docs/dashboard.md)
- [Architecture](docs/architecture.md)
- [Security model](docs/security.md)
- [Troubleshooting](docs/troubleshooting.md)

## Contributing

[CONTRIBUTING.md](CONTRIBUTING.md) covers development and testing. [SECURITY.md](SECURITY.md) describes the private reporting process for security issues.

## License

[MIT](LICENSE)

<p align="center">
  <img src="docs/assets/logo.svg" width="160" height="160" alt="Agent Runner logo">
</p>

<h1 align="center">Agent Runner</h1>

Agent Runner keeps a project's backlog, progress and memory outside your coding agent, and drives Claude Code, Codex, Antigravity or any other CLI agent through that backlog one task at a time. When a session ends, hits a usage limit or crashes, the next one picks up from what is recorded, so long projects keep moving without you typing "continue".

It runs locally. Everything lives in a SQLite database on your machine, agents use their own sign-in, and nothing is sent anywhere by Agent Runner itself.

You can use it just to organize work, connect it to the agent you already use through MCP, or let it run the backlog on its own. In that last mode each task gets a fresh session with a compact context brief. When the project has build and test commands configured, Agent Runner runs them itself, and they decide whether a task is done rather than the agent's report. Unfinished work is continued in a new session, failures are retried with their output, and usage limits pause the run until the provider resets. Optionally, a second agent reviews each verified change before it is accepted.

## Install

There are no prebuilt binaries yet. Build from source with Rust 1.88 or newer; Node.js 22+ is only needed for the optional dashboard.

```sh
git clone https://github.com/JoseLuizjl/AgentRunner.git
cd AgentRunner
(cd apps/dashboard && npm ci && npm run build)   # optional: embeds the dashboard
cargo install --path apps/cli --locked
agent-runner doctor
```

`doctor` checks the data directory, git, the GitHub CLI and which agents are installed and signed in. Agent Runner is tested on Windows and Linux; macOS should work but has not been tested.

To pick a default agent, connect it through MCP and start the daemon at login in one go:

```sh
agent-runner setup --provider claude --integration claude --daemon         # shows what it would do
agent-runner setup --provider claude --integration claude --daemon --yes
```

## Quick start

Register a project and track work without any agent involved:

```sh
cd path/to/project
agent-runner init
agent-runner task add "Add password reset" -a "Reset link expires after one hour"
agent-runner task add "Email templates" --depends-on PRJ-1
agent-runner task next
agent-runner task done PRJ-1 --verify
```

`init` saves the build and test commands it detected in the project's configuration, which lives in Agent Runner's config directory rather than in your repository (`agent-runner project config` shows it). Those commands are what `--verify` and autonomous runs use to decide whether work is done; check them and adjust if needed.

Starting from scratch, `agent-runner new my-app --spec SPEC.md` creates the folder with a git repository, registers it and imports the spec as its backlog. `agent-runner analyze` summarizes an existing project's state and what needs attention.

Import an existing plan instead of typing tasks. Checklists, task tables and headings become milestones, tasks and dependencies:

```sh
agent-runner plan --import ROADMAP.md           # preview
agent-runner plan --import ROADMAP.md --apply
agent-runner plan --prompt SPEC.md --agent claude --apply
```

The last form asks an agent, in a read-only session, to break unstructured text into tasks. Markdown, plain text and PDF files with a text layer are accepted; scanned PDFs need OCR first.

Let an agent work through the backlog:

```sh
agent-runner start --provider claude
agent-runner start --provider codex --detach
agent-runner status
agent-runner stop
```

A run keeps going until the backlog is done, you stop it, or only blocked and failed tasks are left, which it reports. With `--detach` it runs in the background; install the daemon (`agent-runner daemon install --yes`) so waiting and interrupted runs resume on their own, including after a reboot. Add `--isolate` to keep the agent out of your checkout, with verified work committed to one branch named the way your repository names branches, or `--parallel 3` to work on independent tasks at the same time.

For a single request there is no need to plan first:

```sh
agent-runner fix "Startup crashes when the config file is missing"
agent-runner review "Error handling in the sync module"
agent-runner simulate "Sign up and create a first project" --persona "a first-time user on a phone"
```

`simulate` has an agent use the product as that person would and report where it went wrong, without changing code.

## Dashboard

```sh
agent-runner dashboard
```

Opens projects, tasks, roadmap, repository state, memory and agent sessions in your browser, where you can also add projects, manage milestones and tasks, and start, pause, resume or stop runs. It listens on 127.0.0.1 only and updates as runs progress.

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

See [CONTRIBUTING.md](CONTRIBUTING.md). Report security issues privately as described in [SECURITY.md](SECURITY.md).

## License

[MIT](LICENSE)

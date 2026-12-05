# CLI reference

`agent-runner --help` and `agent-runner <command> --help` are authoritative; this page groups the commands by purpose.

## Global options

| Option | Meaning |
|---|---|
| `--json` | Machine-readable output on stdout. Errors are printed as JSON on stderr. |
| `-p, --project <slug\|key\|path>` | Project to act on. Defaults to the registered project that contains the current directory. Also `AGENT_RUNNER_PROJECT`. |
| `-v` | More logging on stderr (repeatable). `AGENT_RUNNER_LOG` accepts tracing filters. |

Exit codes: `0` success, `1` failure, `2` usage error, `3` not found, `4` invalid input or conflict (for example a dependency cycle), `5` unavailable (tool or provider missing), `6` permission required (untrusted configuration, confirmation needed).

## Environment and data

| Command | |
|---|---|
| `doctor` | Data directory, database, configuration, git, GitHub CLI and installed agents. |
| `data paths \| backup [--output] \| check` | Locations, consistent backup, integrity check. |
| `completions <shell>` | Shell completion script. |

## Getting started

| Command | |
|---|---|
| `setup [--provider NAME] [--integration claude\|codex] [--daemon] [--yes]` | Check the environment, set the default agent, install integrations and start the daemon at login. Shows the plan unless `--yes`. |
| `new <path> [--name] [--spec FILE] [--level]` | Create a project folder with a git repository, register it and optionally import a specification as its backlog. |
| `scan` | Rescan registered workspaces and refresh every project's documents and components. |
| `analyze` | Summarize the project: repository state, verification, backlog health, recent runs, usage, and what needs attention. |
| `instructions [--write]` | Show, or write into AGENTS.md (and CLAUDE.md if present), a marked section telling agents how to work with Agent Runner here. Only the marked section is replaced. |

## Projects

| Command | |
|---|---|
| `workspace add <path> [--depth N] [--exclude pattern] [--no-scan]` | Register a folder of projects and discover them. |
| `workspace list \| scan [path] \| remove <path>` | |
| `project add [path] [--name]` | Register one project. Nested paths are refused; they belong to the enclosing project. |
| `project list [--all] \| inspect [project] [--markdown] \| refresh` | |
| `project move <project> <new-path>` | Relocate a project reported as missing. |
| `project set --mode --level --profile --name --description` | |
| `project config [--edit \| --move-out]` | Show where the project's configuration is stored and what it contains; `--edit` opens it in `$VISUAL`, `$EDITOR` or Notepad. `--move-out` moves an approved `.agent-runner/project.toml` into the config directory and removes the folder from the repository. |
| `project trust [--yes \| --revoke]` | Show the verification commands in a repository's `.agent-runner/project.toml`; `--yes` approves the current content. Configuration outside the repository needs no approval. |
| `project archive <project>` \| `restore <project>` | Archiving hides the project from lists and the daemon and stops it from starting runs; its tasks and history are kept. |
| `project remove <project> --yes` | Deletes Agent Runner's data for the project; source files are untouched. Archiving and removal wait until the project's runs have finished. |
| `init [path] [--level] [--force]` | Register the project and write a trusted `project.toml` with detected verification commands. |

## Planning and tracking

| Command | |
|---|---|
| `task add <title> [-d] [--priority] [--kind] [-l label] [-a criterion] [--depends-on KEY] [--feature] [--milestone]` | |
| `task list [-s status] [--label] [--milestone] [--ready] [--all]` | |
| `task show <key>` | Dependencies, verification evidence, sessions and history. |
| `task next [--milestone] [--label]` | The scheduler's choice and why. |
| `task update <key> ...` | Edit fields; labels and criteria are appended. |
| `task dep add\|remove <task> <depends-on>` | Cycles are rejected with the cycle path. |
| `task start \| done [--verify] [--note] \| block -r reason \| reopen \| cancel` | Manual lifecycle. `done --verify` runs the trusted gates and records evidence. |
| `task graph` | Dependency order and critical path. |
| `feature add \| list \| show \| set <key> <maturity> -e evidence [--kind] [--verification id]` | `verified` and `production_ready` need a passing verification record; agent claims cannot mark features functional. |
| `milestone add <title> [--key K] [-d TEXT] \| edit <key> [--title T] [-d TEXT] \| list` | `edit -d ""` removes the description. |
| `plan --import <file\|dir> [--apply]` | Deterministic import of Markdown, text and PDF files (checklists, task tables with ID, dependency and acceptance columns, feature and requirement lists) with source references. PDFs without a text layer are reported, not imported. |
| `plan --prompt <file> [--agent provider] [--apply]` | Store the prompt (on apply) and import it, optionally decomposed by an agent in a read-only session. |
| `bootstrap [--agent provider] [--apply]` | Print the project bootstrap prompt, or run it read-only and preview the proposed backlog. |
| `prompt import <file> [--name] [--category] [--global] \| list \| show <name> [--rev N] \| diff <name> <from> <to>` | Versioned prompts. |
| `export [--dir]` | PROJECT.md, ROADMAP.md, PROGRESS.md, CHECKPOINT.md, TASKS.json, FEATURES.json. |

## Execution

| Command | |
|---|---|
| `start [--provider] [--run-mode native\|task\|managed] [-t KEY] [--milestone] [--label] [--max-iterations] [--max-tasks] [--max-minutes] [--session-timeout] [--fallback] [--detach \| --queue] [--no-wait] [--isolate] [--branch NAME] [--parallel N]` | Start a run, in `task` mode unless configured otherwise (see [Execution modes](autonomous-runs.md#execution-modes)). `--isolate` works in an Agent Runner worktree and commits verified tasks to one branch named after your repository's conventions (choose it with `--branch NAME`); `--parallel N` starts N such runs in the background. |
| `build \| fix \| improve \| polish \| refactor \| optimize \| test \| review \| audit \| research "<request>"` | One task plus a scoped run, in `native` mode unless `--run-mode` or the configuration says otherwise. `--no-run` only creates the task. |
| `design "<request>" --mode audit\|redesign\|implement\|validate` | |
| `simulate "<scenario>" [--persona TEXT]` | An agent uses the product as the persona would, without changing code, and reports problems as proposed follow-ups. |
| `maintain "<area>"` | Small, verified maintenance fixes; anything larger becomes a proposal. |
| `workflow list \| show <name> \| run <name> "<request>"` | Built-in workflows and custom ones from `[[workflow]]` in `project.toml`. |
| `release [VERSION] [--since REF] [--output FILE] [--tag --yes]` | Draft release notes from completed tasks and commits since the last tag. `--tag --yes` creates a local annotated tag; nothing is pushed. |
| `status [--all] [--compact]` | Runs, current task, wait state, heartbeat. |
| `stop [run] \| pause [run] \| resume [run] [--detach]` | |
| `run list [--all] \| show <id>` | |
| `session list [--all] \| show <id> \| log <id> [--tail N]` | |
| `session diff <id> [--stat]` | Changes the session made to the working tree. `--stat` lists files with added and removed line counts. |
| `provider list \| doctor <name>` | Installation, version, sign-in status and capability matrix. |
| `daemon run [--once] \| start \| stop \| status \| install [--yes] \| uninstall [--yes]` | |

## Knowledge

| Command | |
|---|---|
| `memory add <title> -b body [-k kind] [--tag] [--task] [--source]` | |
| `memory search \| list \| show \| forget \| stale [--clear] \| prune [--older-than-days] \| export [-o]` | |
| `context search <query>` | References across memories, documents and tasks. |
| `context get <reference>` | Expand `memory:12`, `doc:README.md`, `task:AR-3` or `checkpoint:4`. |
| `context show [task] [--budget N] [--level minimal\|standard] [--provider NAME]` | The packet an agent would receive, with sources and omissions. The provider defaults to `default_provider`. |
| `context instructions [--provider NAME]` | The project's instruction files and skills, which ones the provider reads on its own, CONTRIBUTING files, folders where `AGENTS.md` and `CLAUDE.md` differ, and what Agent Runner adds to task prompts. |
| `context handoff` | Compact state summary for a new session. |

## Repositories and integrations

| Command | |
|---|---|
| `repo status \| log [--limit] \| branches` | Local git state for every repository in the project. |
| `github status \| sync \| repo \| issues \| prs \| runs \| releases \| milestones [--refresh]` | Read-only, through `gh`, cached locally. |
| `integration install\|uninstall <claude\|codex> [--yes] [--no-hooks]` | Preview unless `--yes`. |
| `integration list \| doctor` | |
| `mcp serve` | MCP server over stdio, started by coding agents. |
| `dashboard [--port] [--no-open]` | Local dashboard on 127.0.0.1. |

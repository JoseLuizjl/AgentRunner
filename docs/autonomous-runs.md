# Autonomous runs

A run is an explicit authorization for Agent Runner to work through a project's actionable tasks with a coding agent. Nothing runs because a project was registered or the daemon started; a run always begins with `agent-runner start`, a mode command such as `agent-runner fix`, or `agent-runner resume`.

## The loop

For each iteration Agent Runner:

1. Recovers state: runs whose heartbeat stopped are marked interrupted and their task leases are released.
2. Selects the next task deterministically: ready tasks (all dependencies completed, no cooldown, no live lease) ranked by priority, then by how much downstream work they unblock, then by backlog order.
3. Leases the task to the run. Only one run can hold a task; a background thread renews the lease and the run heartbeat.
4. Builds a context packet within a token budget (6,000 by default): project identity, references to agent instruction files, completed prerequisites, earlier failed attempts of this task, related memories, the latest checkpoint and the task's source references. Sections that do not fit are dropped and recorded.
5. Starts a fresh agent session with the task prompt. The prompt includes the acceptance criteria, the verification commands that will run, the rules (stay in scope, do not weaken tests, report blockers) and the required final report block.
6. Inspects the repository: files changed since the task's baseline, excluding changes that were already present.
7. Runs verification gates from `.agent-runner/project.toml`, if the file is trusted.
8. Decides and records the outcome as a checkpoint, a task transition, session usage, events and memory.

## How a task completes

| Agent report | Changes | Verification | Result |
|---|---|---|---|
| `completed` or no report | any | required gates pass | `completed`, source `verified` |
| `completed` | any | no gates configured | `completed`, source `agent_reported` |
| no report | none | no gates configured | failed attempt: no evidence |
| any | any | a required gate fails | failed attempt with the gate output |
| `blocked` | any | not run | `blocked` with the agent's reason |
| `failed` | any | not run | failed attempt |

Without verification commands, completion rests on the agent's report and is labeled `agent_reported` rather than `verified`. Configure and trust verification commands to get independently verified completion. `execution.require_changes = true` additionally fails attempts that change nothing.

A failed attempt moves the task to `retrying` with a cooldown (30 seconds, doubling, at most 10 minutes) and records a failure memory that is included in the next attempt's prompt. When attempts are exhausted (`max_attempts`, default 3) the task becomes `failed`. Blocked and failed tasks never stop unrelated work; tasks that depend on them wait.

## Stopping conditions

A run ends when:

- every task in scope is completed (`scope_complete`);
- nothing is actionable because remaining tasks are blocked, failed or waiting on other runs (`no_actionable_tasks`);
- the iteration, task or time budget is reached (`budget_exhausted`);
- several iterations in a row complete nothing (`no_progress`, default 3);
- you run `agent-runner stop` (the current agent process tree is terminated) or `agent-runner pause` (stops after the current task);
- the provider needs authentication or is missing, or the verification configuration is not trusted.

## Usage limits and outages

Usage limits, rate limits, network errors and provider outages are transient: the task returns to `pending` without consuming an attempt.

- Claude Code reports `rate_limit_event`s with a reset time; Codex failures sometimes state one. When a reset time is known, the run waits until then. Otherwise it uses exponential backoff with jitter (5 minutes doubling, capped at 2 hours).
- A foreground run waits in place (up to 6 hours by default). With `--no-wait`, or for longer waits, the run is parked as `waiting` and the daemon resumes it when the time comes; Agent Runner starts the daemon for you when this happens.
- After `runs.max_usage_limit_waits` waits (default 6) the run stops.
- If `runs.allow_provider_fallback = true` (or `start --fallback`) and `runs.fallback_providers` lists other providers, the run switches to the first available one. Fallback is off by default and never uses a provider you have not configured.

## Background execution

- `agent-runner start --detach` starts the run in a detached worker process and returns.
- `agent-runner start --queue` records the run for the daemon to start.
- `agent-runner daemon start` runs the daemon; `agent-runner daemon install` previews automatic startup at login (Windows Task Scheduler or a systemd user service) and `--yes` applies it.
- Interrupted runs (for example after a reboot) are only resumed automatically when `runs.auto_resume_after_restart = true`; otherwise `agent-runner resume` resumes them.

## Mode commands

`build`, `fix`, `design --mode audit|redesign|implement|validate`, `improve`, `polish`, `refactor`, `optimize`, `test`, `review`, `audit` and `research` create one task with mode-specific instructions and run it immediately (or just create it with `--no-run`). No roadmap, milestone or feature records are created. `review`, `audit`, `research` and the design audit/validate modes instruct the agent not to change code.

## What is recorded

- Session logs (secrets redacted) and prompts under the data directory's `sessions/` folder.
- Token usage when the provider reports it, labeled `provider_reported`. Claude Code's `total_cost_usd` is shown as a list-price estimate, not a bill.
- Commands the agent ran and files it changed, as reported by the provider's event stream.
- Verification results with command, exit code, redacted output excerpt, duration, revision and environment.

Agent Runner does not store model reasoning.

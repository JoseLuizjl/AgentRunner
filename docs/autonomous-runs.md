# Autonomous runs

A run is Agent Runner working through a project's backlog with a coding agent. Runs only start when you ask for one: `agent-runner start`, a single-request command such as `agent-runner fix`, or `agent-runner resume`. Registering a project or starting the daemon never starts work on its own.

## What happens in each step

Each step picks one task and gives it to a fresh agent session.

The next task is chosen deterministically: among tasks whose dependencies are complete and that aren't cooling down after a failure, the highest priority wins, then the one that unblocks the most other work, then backlog order. The run takes a lease on the task so no other run can work on it, and renews it along with its own heartbeat while the session runs.

In the default `task` mode, the prompt contains the task, its acceptance criteria, the verification commands that will be run, a few rules (stay in scope, don't weaken tests, leave version control to Agent Runner, report blockers) and the result block format. It doesn't describe the project or tell the agent how to work: the agent runs in the repository and uses its own instructions, skills and workflow. [Execution modes](#execution-modes) send less, or check more.

Below that comes a short context brief, built within a token budget (6,000 by default), with what the agent can't see in the repository. With `runs.context = "standard"` (the default) it names the project's agent instruction files that the provider doesn't read on its own (see [Instruction files](providers.md#instruction-files)), completed prerequisites, earlier failed attempts at this task, related project memory (decisions and conventions, not run history) and the task's source references. With `"minimal"` it keeps only earlier attempts and source references. Other tasks' blockers and checkpoints are never included, so one task's environment problem isn't repeated into the next. `agent-runner context show <task>` prints the brief a task would get.

When the session ends, Agent Runner looks at what changed in the repository, runs the project's verification commands (see [Project configuration](configuration.md#project-configuration)), and records the outcome: a checkpoint, the task's new status, session usage and events.

## Execution modes

A run's mode decides how much Agent Runner adds to the prompt and how strictly it accepts the result:

- `native` sends the task title, description and acceptance criteria, the chosen workflow's instructions (such as those of `fix` or `review`), the continuation note when earlier work exists, a line asking the agent not to commit, and the result block. There are no rules or check list, and the context brief is always minimal. Verification commands still run after the session.
- `task` is the prompt described above.
- `managed` uses the `task` prompt and refuses to run without at least one required, approved verification command. A session that ends without a result block isn't accepted even when verification passes; it continues, or counts as a failed attempt. Every change is reviewed (see [Independent review](#independent-review)), by the `[review]` provider or, without one, by a separate session of the run's own provider, and a review that can't run is a failed attempt instead of being skipped.

Single requests such as `agent-runner fix "..."` run in `native` mode and `agent-runner start` in `task` mode. `--run-mode` chooses the mode for one run, `execution.mode` for a project and `runs.mode` for all projects (see [Configuration](configuration.md)), in that order. The mode is stored with the run, so a resumed run keeps it, and `agent-runner run show` prints it.

## When a task counts as done

Agent Runner measures progress itself. Before and after each session it fingerprints the working tree (tracked and untracked files, respecting `.gitignore`), so "progress" means the repository content actually changed. Outside a git repository it falls back to the files the agent reports.

When a session reports `completed`, or ends without reporting anything after changing the repository, Agent Runner runs the required verification commands. If they pass and the task changed the repository, it is completed and recorded as `verified`. Passing commands on an untouched repository prove nothing about the task: a session that changed nothing and didn't report completion is a failed attempt, and a `completed` report without changes is recorded as `agent_reported`. This needs a git repository; outside one, Agent Runner can't see what changed and relies on the verification commands alone. If the project has no verification commands, only a session that reports `completed` completes the task, and it is recorded as `agent_reported`. Configure and trust verification commands if you want completion to be checked independently.

When a session changed only documentation (Markdown, reStructuredText, AsciiDoc, plain text and images), the verification commands are skipped, since they can't be affected, and a `completed` report is recorded as `agent_reported`. The prompt tells the agent which commands Agent Runner will run after the session, outside the agent's sandbox, and asks it not to report the task blocked because a check fails only in its own environment.

If a session made progress but didn't finish, the task continues in a new session instead of failing. That covers an agent that reports `partial`, a session that times out or runs out of context, a crash after real changes, and a session whose changes still fail verification. The next session gets a continuation note in its prompt: why the last one stopped, its summary, the files changed so far and any failing verification output. It starts from the repository as the previous session left it. Continuations don't use up attempts, but they are capped per task by `execution.max_continuations` (8 by default).

A session that changed nothing, reports `failed`, or exceeds the continuation cap counts as a failed attempt. The task waits a short cooldown (30 seconds, doubling, at most 10 minutes) and the failure goes into the next attempt's prompt. After `max_attempts` (3 by default) the task is marked `failed`. A task can therefore take at most `max_continuations + max_attempts` sessions.

An agent that reports `blocked` with a reason moves the task to `blocked` until you unblock it. The reason is classified as credentials, network, environment, missing tool, approval, conflict or other. When the blocker is about the agent's own environment (credentials, a sandbox restriction or a missing tool), the session changed the repository and verification commands are configured, Agent Runner runs the commands itself instead; if they pass, the task completes as `verified`. This handles agents whose sandbox can't reach the system credential store, such as the Codex Windows sandbox. A blocked session that changed files counts as progress, and with `--isolate` its changes are kept under the task's ref. Blocked and failed tasks never stop unrelated work; only the tasks that depend on them wait. Set `execution.require_changes = true` if a session that changes nothing should never count as done.

## Independent review

A project can have a second agent review each change before it is accepted. Add a reviewer to the project configuration (`agent-runner project config --edit`):

```toml
[review]
provider = "codex"
```

After the verification commands pass on a task that changed the repository, the reviewer gets a read-only session with the task, its acceptance criteria, the verification results and the diff since the task started (including new files). It answers with `approve` or `changes_requested` and a list of findings. Approval completes the task. Requested changes send the task back for another session with the findings in its continuation note; this counts against `execution.max_continuations`, after which further rejections are failed attempts. If the review can't run at all (the provider is missing, fails or returns no verdict), the task is completed and a `review.unavailable` event records why. Review sessions appear in the session list like any other.

The reviewer can be the same provider as the implementer, but a different one gives a more independent opinion.

## When a run stops

A run finishes when every task in scope is complete, or when the only tasks left are blocked, failed or held by another run. It also stops when you run `agent-runner stop` (which terminates the agent's whole process tree) or `agent-runner pause` (after the current task), when a budget you set with `--max-iterations`, `--max-tasks` or `--max-minutes` runs out, after three sessions in a row that neither complete a task nor change the repository (`runs.max_consecutive_no_progress`), and when two tasks in a row are blocked by the same credentials, network, environment or missing-tool problem (`environment_blocked`), so the rest of the backlog doesn't spend a session each rediscovering it. It stops early if the provider isn't installed or signed in, or if the verification commands changed since you trusted them.

There is no limit on the number of sessions by default.

## Usage limits and outages

Usage limits, rate limits, network errors and provider outages don't count as failures. The task goes back to the queue and the run waits.

Claude Code reports when a limit resets, and Codex sometimes says so in its error message. When the reset time is known, the run waits until then, however long that is. When it isn't, the run backs off (5 minutes, doubling, capped at 2 hours) and gives up after `runs.max_usage_limit_waits` waits in a row without progress (12 by default, roughly 18 hours).

A run in the foreground waits in place for up to 6 hours. Longer waits, or any wait when you pass `--no-wait`, park the run as `waiting`; the daemon resumes it when the time comes and is started for you if it isn't running.

Provider fallback is off by default. With `runs.allow_provider_fallback = true` (or `start --fallback`), a run that hits a limit switches to the first available provider in `runs.fallback_providers`. It never uses a provider you haven't configured.

## Background runs and restarts

`agent-runner start --detach` runs in a background worker and returns immediately; `--queue` leaves the run for the daemon to start.

The daemon resumes waiting runs when their reset time passes, and resumes runs that were interrupted by a crash, a closed terminal or a reboot. To have that work after a reboot, install it once so it starts at login:

```sh
agent-runner daemon install          # shows what it would set up
agent-runner daemon install --yes    # Task Scheduler on Windows, a systemd user service on Linux
```

A run that gets interrupted three times without making progress in between (`runs.max_auto_resumes`) is left alone until you run `agent-runner resume`, so a crash loop doesn't keep restarting it. Set `runs.auto_resume_after_restart = false` to resume interrupted runs only by hand.

## Isolated and parallel runs

By default a run works in your checkout. With `--isolate`, it works in its own git worktree under the data directory instead, so your working tree and current branch are never touched:

```sh
agent-runner start --provider codex --isolate
agent-runner start --provider codex --parallel 3
```

Verified tasks are committed, one commit per task, to a single branch for the run. Pass `--branch NAME` to choose it; otherwise it is named after the run's milestone or task and your repository's existing branches, such as `feat/agent-provider-engine` when the repository uses `feat/` and `fix/` prefixes or `feature/...` when it uses Git Flow names. The branch starts at your current `HEAD` if it doesn't exist yet, and a later run with the same scope continues on it. It must not be checked out in another worktree, including your own checkout. Review it and merge it like any other branch.

Work in progress never becomes a branch. When a session ends without finishing, its changes are committed under `refs/agent-runner/tasks/<task key>`, a ref that doesn't show up in `git branch` and isn't pushed, so a continuation picks up the same state even when another worktree runs it. The ref is removed once the task's commit is on the run branch. If applying a verified task conflicts with work already on the branch, the task is blocked with the conflicting files listed and its work stays under that ref. Changes found in a worktree from an interrupted session are saved under `refs/agent-runner/rescued/` before the worktree is reused. List these refs with `git for-each-ref refs/agent-runner/`.

Runs before version 0.2 used `agent-runner/integration` and `agent-runner/<task key>` branches. They are no longer created, and existing ones are left as they are.

`--parallel N` (up to 8) starts N isolated runs in the background, each with its own worktree. They share the backlog and never take the same task. Dependent tasks wait until their prerequisites are merged, so they start from the merged result.

Each worktree is kept between tasks, so ignored build directories survive and builds after the first one are incremental. The first task in a new worktree pays for a full build. Isolation needs a git repository; verification commands run inside the worktree.

## Single requests

`build`, `fix`, `improve`, `polish`, `refactor`, `optimize`, `test`, `review`, `audit`, `research`, `simulate`, `maintain` and `design --mode audit|redesign|implement|validate` create one task with instructions for that kind of work and run it straight away. Pass `--no-run` to only create the task. These commands don't create milestones or features. `review`, `audit`, `research`, `simulate` and the audit and validate design modes tell the agent not to change code; this is an instruction to the agent, not a sandbox.

`simulate` is synthetic user testing: the agent takes on a persona (`--persona "a first-time user on a phone"`), uses the product through its real interface, and reports where it got stuck or something failed, with follow-up proposals for each problem.

Projects can define their own workflows in `project.toml` and run them with `agent-runner workflow run <name> "<request>"`:

```toml
[[workflow]]
name = "migration"
description = "Database schema changes"
instructions = "Write a forward-only migration and test it against a copy of the data."
changes_code = true
```

## What is recorded

Each session's prompt and log are kept under the data directory's `sessions/` folder. Both go through secret redaction before they are written; the agent itself receives the prompt unredacted. Agent Runner also records token usage when the provider reports it (labeled `provider_reported`; Claude Code's cost figure is a list-price estimate, not a bill), the commands the agent ran and the files it changed, and every verification result with its command, exit code, output excerpt, duration and revision. Model reasoning is not stored.

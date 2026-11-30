# Agent integrations

Integrations let you keep using Claude Code or Codex normally while they read and update the project's tasks, memory and context through Agent Runner. Everything is optional; if Agent Runner is missing or a directory is not registered, the agents behave as before.

## Install

```sh
agent-runner integration install claude          # preview
agent-runner integration install claude --yes    # apply
agent-runner integration install codex --yes
agent-runner integration list
agent-runner integration uninstall claude --yes
```

For Claude Code, install:

1. Registers the MCP server with `claude mcp add --scope user agent-runner -- <agent-runner> mcp serve`.
2. Writes a skill at `~/.claude/skills/agent-runner/SKILL.md` describing when to use the tools. An existing skill not created by Agent Runner is left alone.
3. Adds `SessionStart` and `SessionEnd` hooks running `<agent-runner> hook claude` to `~/.claude/settings.json`, after backing the file up to `settings.json.agent-runner.bak`. Other settings and hooks are preserved. Skip with `--no-hooks`.

For Codex, install registers the MCP server with `codex mcp add agent-runner -- <agent-runner> mcp serve`.

Uninstall removes only what install added: the MCP registration, the marked skill file and Agent Runner's hook commands. Other commands that share a hook entry are kept.

`CLAUDE_CONFIG_DIR` is honored for the Claude configuration directory.

## MCP tools

`agent-runner mcp serve` implements the MCP stdio transport (protocol versions 2025-06-18, 2025-03-26 and 2024-11-05). The project is the registered project containing the server's working directory, or the `project` argument.

| Tool | Purpose |
|---|---|
| `project_status` | Identity, task counts, next task, active runs. |
| `task_next`, `task_list`, `task_show` | Read the backlog. |
| `task_start` | Mark a task as being worked on in this session. |
| `task_block` | Record a blocker that needs a human. |
| `task_complete` | Run the trusted verification commands and complete the task only if they pass; returns the failing output otherwise. Without trusted gates it refuses and asks for a human to complete the task. |
| `task_propose` | Propose new work as a requirement for review. |
| `memory_search`, `memory_add` | Project memory with provenance `mcp`. |
| `context_search`, `context_get`, `context_handoff` | Progressive retrieval. |
| `checkpoint_add` | Record progress. |

`task_complete` and `task_block` refuse tasks that an autonomous run is currently working on; the run verifies and records those outcomes itself.

Validated with Claude Code: a session started with `--mcp-config` called `project_status` and `memory_add` against a real project.

## Session hooks (Claude Code)

On `SessionStart` the hook records a session (origin `hook`) for the registered project containing the session's working directory. In assisted and autonomous projects it also prints a compact handoff (progress, next task, blockers, recent failures), which Claude Code adds to the session's context. Observer projects are recorded without injecting anything.

On `SessionEnd` it reads the transcript to record the model, token usage (as reported in the transcript), edited files and the number of shell commands.

Sessions started by Agent Runner itself (during `agent-runner start` and the mode commands) are already recorded by the run, so the hook ignores them.

Hooks always exit successfully and print nothing for unregistered directories, so they cannot break a session.

## Bootstrap

`agent-runner bootstrap` prints a prompt that asks an agent to audit the repository (purpose, stack, maturity, working and missing functionality, problems, build and test commands, existing plans) and propose a backlog sized to the project. `agent-runner bootstrap --agent claude` runs it read-only and shows the proposal as a plan preview; `--apply` creates it.

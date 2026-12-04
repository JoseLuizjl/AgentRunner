# Agent integrations

If you prefer to keep working in Claude Code or Codex yourself, the integration lets them read and update the project's tasks, memory and context through Agent Runner. It's optional. Agents behave as before in directories that aren't registered, or if Agent Runner is uninstalled.

## Installing

```sh
agent-runner integration install claude          # shows what would change
agent-runner integration install claude --yes
agent-runner integration install codex --yes
agent-runner integration list
agent-runner integration uninstall claude --yes
```

For Claude Code this registers the MCP server (`claude mcp add --scope user agent-runner -- <agent-runner> mcp serve`), writes a skill to `~/.claude/skills/agent-runner/SKILL.md` that tells the agent when to use it, and adds `SessionStart` and `SessionEnd` hooks to `~/.claude/settings.json`. The settings file is backed up to `settings.json.agent-runner.bak` first, and your other settings and hooks are kept. Pass `--no-hooks` to skip the hooks. `CLAUDE_CONFIG_DIR` is respected.

For Codex it registers the MCP server with `codex mcp add agent-runner -- <agent-runner> mcp serve`.

Uninstalling removes only what was added: the MCP registration, Agent Runner's own skill file and its hook commands. A skill or hook command that Agent Runner didn't write is left alone.

## MCP server

`agent-runner mcp serve` speaks MCP over stdio (protocol versions 2025-06-18, 2025-03-26 and 2024-11-05). Tools act on the registered project that contains the server's working directory, or on the project named in the `project` argument.

| Tool | Purpose |
|---|---|
| `project_status` | Project, task counts, next task, active runs |
| `task_next`, `task_list`, `task_show` | Read the backlog |
| `task_start` | Mark a task as in progress in this session |
| `task_block` | Record a blocker that needs you |
| `task_complete` | Run the trusted verification commands and complete the task only if they pass |
| `task_propose` | Save suggested work as a proposed requirement |
| `memory_search`, `memory_add` | Project memory; search is semantic when local embeddings are configured |
| `context_search`, `context_get`, `context_handoff` | Search and expand project context |
| `checkpoint_add` | Record progress |

`task_complete` refuses when the project has no trusted verification commands, and returns the failing output when they fail. `task_complete` and `task_block` also refuse tasks that an autonomous run is working on, because the run records those outcomes itself.

## Claude Code hooks

When a Claude Code session starts in a registered project, the hook records it. In assisted and autonomous projects it also prints a short summary (progress, next task, blockers, recent failures) that Claude Code adds to the session's context. When the session ends, the hook reads the transcript for the model, token usage, edited files and number of shell commands. The transcript itself isn't copied.

Sessions started by Agent Runner during a run are already recorded by the run, so the hook ignores them. The hook always exits successfully and prints nothing outside registered projects, so it can't break a session.

## Bootstrapping an existing project

`agent-runner bootstrap` prints a prompt that asks an agent to audit the repository (what it is, what works, what's missing, how to build and test it, existing plans) and propose a backlog. `agent-runner bootstrap --agent claude` runs that prompt read-only and shows the proposed backlog as a preview; add `--apply` to create it.

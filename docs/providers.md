# Providers

A provider is the coding agent a run hands tasks to. Agent Runner starts the agent's own CLI with its existing sign-in; it never reads credentials, calls private endpoints or uses a paid API on your behalf.

```sh
agent-runner provider list
agent-runner provider doctor claude
```

`provider doctor` shows whether the CLI is installed and signed in, its version, and which capabilities Agent Runner can use with it.

Claude Code, Codex and Antigravity have built-in adapters. Any other agent with a command-line interface can be used through a command provider; Gemini CLI, Aider and Cursor's CLI don't have built-in adapters yet.

## Claude Code

Agent Runner runs `claude -p --output-format stream-json --verbose --permission-mode <mode>` and sends the prompt on standard input.

The permission mode defaults to `acceptEdits`, so the agent can edit files but needs approval for other tools. The run's verification commands are pre-approved through `--allowedTools` (both the `Bash(...)` and `PowerShell(...)` forms), which lets the agent run exactly those checks. Change the mode with `providers.claude.permission_mode`; planning sessions use `plan`, which is read-only.

From the event stream Agent Runner takes the session id and model, the commands and file edits, `rate_limit_event`s with their reset times, and the final result with token usage and a cost estimate. Sign-in status comes from `claude auth status`.

## Codex

Agent Runner runs `codex exec --sandbox <mode> --cd <project> --json --skip-git-repo-check -` with the prompt on standard input. The sandbox defaults to `workspace-write`; planning sessions use `read-only`. Change it with `providers.codex.sandbox`.

From the event stream it takes the thread id, agent messages, executed commands, file changes, token usage and failures. Sign-in status comes from `codex login status`. Codex doesn't report remaining quota, so a reset time is only known when its error message states one. Codex counts cached input inside its input total; Agent Runner stores the cached part separately, and the CLI and dashboard show new input, output and cached reads apart, since cached reads dominate long sessions and cost far less.

`codex exec` runs with approvals disabled and refuses MCP tool calls that would need approval, which by default includes Agent Runner's own tools. When your Codex configuration has an MCP server that runs `agent-runner mcp serve`, Agent Runner adds `-c mcp_servers.<name>.default_tools_approval_mode="approve"` to its sessions so the agent can use those tools. Your configuration file isn't changed and other servers are unaffected.

Commands the agent runs go through the Codex sandbox, not your shell. With `[windows] sandbox = "elevated"` they run as separate sandbox accounts that can't use the Windows Credential Manager, and the `workspace-write` sandbox has no network access unless `sandbox_workspace_write.network_access = true`. Tests that store credentials or tools like `gh` can therefore fail in a session while working in your terminal. `agent-runner doctor` points this out; Agent Runner's own verification runs outside the sandbox.

## Antigravity

Agent Runner runs `agy --output-format stream-json -p <prompt>`. Prompts longer than about 24,000 characters are written to a file instead, and the agent is told to read it (the file's folder is added with `--add-dir`).

By default no `--mode` is passed, so Antigravity uses your own permission settings. In headless mode Antigravity can't ask for approval: commands your settings don't allow are denied, and a session that stops because of denied actions is reported as a permission failure. Set `providers.antigravity.permission_mode = "accept-edits"` to allow only file edits; the run's verification commands are then allowed through a per-session `--settings` rule. Planning sessions use `--mode plan`. Antigravity has no sign-in status command, so `provider doctor` shows sign-in as unknown.

## Other agents

Configure any CLI agent as a command provider in `config.toml`:

```toml
[providers.aider]
kind = "command"
command = "aider"
args = ["--yes-always", "--message-file", "{prompt_file}"]
```

`{prompt_file}`, `{prompt}` and `{cwd}` are replaced in `args`; without a prompt placeholder the prompt goes to standard input. The exit code decides success and the last lines of output are treated as the final message. Command providers have no event stream, usage reporting or session resume. Have the agent print an `agent-runner-result` block (below) so blocked and partial work is reported accurately.

## Instruction files

Agent Runner doesn't copy instruction files into prompts. Each provider reads its own, following its documented rules, and a task prompt names only the instruction files the provider won't read itself, so the agent can open the ones that apply. Sessions start at the project root (or the same place in a worktree).

- Claude Code reads `CLAUDE.md`, `.claude/CLAUDE.md`, `CLAUDE.local.md` and `.claude/rules/*.md` at the root when it starts, and the ones in a subdirectory when it works there. It reads `AGENTS.md` instead only when there is no `CLAUDE.md` or `CLAUDE.local.md` (version 2.1.277 or later), and an `@AGENTS.md` import in `CLAUDE.md` loads both. The `instructionFiles` setting in `~/.claude/settings.json` changes this and is taken into account.
- Codex reads `AGENTS.override.md`, or else `AGENTS.md`, at the project root, plus any `project_doc_fallback_filenames`, up to `project_doc_max_bytes` (32 KiB by default). Files in subdirectories aren't read because it starts at the root.
- Antigravity reads `GEMINI.md` and `AGENTS.md` at the workspace root. Its documentation doesn't cover nested files, so they are shown as undocumented.

Files with identical content are marked, and only the first is named in prompts. `agent-runner context instructions --provider NAME` and the Instructions tab under Knowledge in the dashboard show the result for a project, along with the user-level files the provider reads in every project (`~/.claude/CLAUDE.md`, `~/.codex/AGENTS.md`, `~/.gemini/GEMINI.md`).

The same view lists the project's skills and whether the provider finds them: Claude Code reads `.claude/skills/<name>/SKILL.md` (at the root when it starts, in a subdirectory once it works there), and Codex reads `.agents/skills/**/SKILL.md` at the root. Both list a skill's name and description at the start and read the rest when they use it. Skills aren't named in prompts. It also lists `CONTRIBUTING` files, which no supported provider reads on its own, and notes folders where `AGENTS.md` and `CLAUDE.md` differ and `CLAUDE.md` doesn't import `AGENTS.md`, since Codex and Claude Code then get different instructions. Agent Runner doesn't decide which of the two is right.

## Capabilities

| Capability | Claude Code | Codex | Antigravity | Command |
|---|---|---|---|---|
| Streaming events | yes | yes | yes | no |
| Token usage | yes | yes | yes | no |
| Rate limit events with reset time | yes | no | no | no |
| Cost estimate | yes | no | no | no |
| Sandbox | no | yes | no | no |
| Permission modes | yes | yes | yes | no |
| MCP and integration install | yes | yes | no | no |
| Session hooks | yes | no | no | no |
| Sign-in check | yes | yes | no | no |

## Failures

Agent Runner classifies a failed session from the provider's structured events first and its error text second. Usage limits, rate limits, network errors and provider outages are temporary: the run waits and the task doesn't lose an attempt. A session that timed out or ran out of context is continued if it made progress. Missing installations, expired sign-in and unsupported options stop the run, since retrying won't help. Anything else counts as a failed attempt.

## The result block

The prompt asks the agent to end with a block like this:

````
```agent-runner-result
{"status": "completed", "summary": "...", "blocker": "...", "follow_up": ["..."]}
```
````

`status` is `completed`, `partial`, `blocked` or `failed`. Titles in `follow_up` are saved as proposed requirements; they are never scheduled automatically.

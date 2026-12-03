# Providers

A provider is the coding agent a run hands tasks to. Agent Runner starts the agent's own CLI with its existing sign-in; it never reads credentials, calls private endpoints or uses a paid API on your behalf.

```sh
agent-runner provider list
agent-runner provider doctor claude
```

`provider doctor` shows whether the CLI is installed and signed in, its version, and which capabilities Agent Runner can use with it.

Claude Code and Codex have built-in adapters and have both completed and verified real tasks end to end (Claude Code 2.1.332 and Codex 0.172.0). Any other agent with a command-line interface can be used through a command provider. Agents such as Gemini CLI, Aider or Cursor's CLI don't have built-in adapters yet.

## Claude Code

Agent Runner runs `claude -p --output-format stream-json --verbose --permission-mode <mode>` and sends the prompt on standard input.

The permission mode defaults to `acceptEdits`, so the agent can edit files but needs approval for other tools. The run's verification commands are pre-approved through `--allowedTools` (both the `Bash(...)` and `PowerShell(...)` forms), which lets the agent run exactly those checks. Change the mode with `providers.claude.permission_mode`; planning sessions use `plan`, which is read-only.

From the event stream Agent Runner takes the session id and model, the commands and file edits, `rate_limit_event`s with their reset times, and the final result with token usage and a cost estimate. Sign-in status comes from `claude auth status`.

## Codex

Agent Runner runs `codex exec --sandbox <mode> --cd <project> --json --skip-git-repo-check -` with the prompt on standard input. The sandbox defaults to `workspace-write`; planning sessions use `read-only`. Change it with `providers.codex.sandbox`.

From the event stream it takes the thread id, agent messages, executed commands, file changes, token usage and failures. Sign-in status comes from `codex login status`. Codex doesn't report remaining quota, so a reset time is only known when its error message states one.

## Other agents

Configure any CLI agent as a command provider in `config.toml`:

```toml
[providers.aider]
kind = "command"
command = "aider"
args = ["--yes-always", "--message-file", "{prompt_file}"]
```

`{prompt_file}`, `{prompt}` and `{cwd}` are replaced in `args`; without a prompt placeholder the prompt goes to standard input. The exit code decides success and the last lines of output are treated as the final message. Command providers have no event stream, usage reporting or session resume. Have the agent print an `agent-runner-result` block (below) so blocked and partial work is reported accurately.

## Capabilities

| Capability | Claude Code | Codex | Command |
|---|---|---|---|
| Streaming events | yes | yes | no |
| Token usage | yes | yes | no |
| Rate limit events with reset time | yes | no | no |
| Cost estimate | yes | no | no |
| Sandbox | no | yes | no |
| Permission modes | yes | yes | no |
| MCP and integration install | yes | yes | no |
| Session hooks | yes | no | no |
| Sign-in check | yes | yes | no |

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

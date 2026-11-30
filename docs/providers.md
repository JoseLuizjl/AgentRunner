# Providers

Agent Runner drives coding agents through their official command-line interfaces and their existing sign-in. It never reads credentials from undocumented locations, calls private endpoints or switches you to a paid API.

```sh
agent-runner provider list
agent-runner provider doctor claude
```

## Claude Code

Invocation: `claude -p --output-format stream-json --verbose --permission-mode <mode>` with the prompt on standard input.

- Permission mode defaults to `acceptEdits` (file edits allowed, other tools need approval). The run's trusted verification commands are pre-approved with `--allowedTools "Bash(<command>)"` (and the `PowerShell(...)` form) so the agent can run exactly those checks. Set `providers.claude.permission_mode` to change the mode; read-only planning sessions use `plan`.
- Events used: `system/init` (session id, model), assistant tool uses (commands, file edits), `rate_limit_event` (limit status and reset time), `result` (final message, token usage, cost estimate, errors).
- Sign-in status comes from `claude auth status`.

Validation: two dependent tasks on a sample project were completed by Claude Code 2.1.332 and verified by Agent Runner with `python -m unittest`, without manual prompts.

## Codex

Invocation: `codex exec --sandbox <mode> --cd <project> --json --skip-git-repo-check -` with the prompt on standard input. The adapter can also resume a thread (`codex exec ... resume <thread>`), but the run loop currently starts a fresh session for every attempt and carries context through the prompt instead.

- Sandbox defaults to `workspace-write`; read-only planning sessions use `read-only`. Set `providers.codex.sandbox` to change it.
- Events used: `thread.started`, `item.completed` (agent messages, command executions, file changes, errors), `turn.completed` (token usage), `turn.failed` and `error`.
- Sign-in status comes from `codex login status`. Codex does not report remaining quota; reset times are used only when an error message states one.

Validation: Codex 0.172.0 completed a task on a sample project (it wrote failing tests, implemented the function and reported completion); Agent Runner verified it with `python -m unittest` and recorded the thread id and provider-reported token usage. The event parser is also tested against a captured real `codex exec --json` stream.

## Command providers

Any CLI agent can be used through a command provider:

```toml
[providers.aider]
kind = "command"
command = "aider"
args = ["--yes-always", "--message-file", "{prompt_file}"]
```

Capabilities are minimal: no streaming events, no session resume, no usage reporting. Success is the exit code; the last lines of output are the final message. Print an `agent-runner-result` block to report blocked or failed tasks precisely.

## Capability matrix

`agent-runner provider doctor <name>` prints what each adapter supports. Missing capabilities are reported as unavailable rather than emulated.

| Capability | Claude Code | Codex | Command |
|---|---|---|---|
| Headless execution | yes | yes | yes |
| Streaming events | yes | yes | no |
| Session resume | yes | yes | no |
| Token usage | yes | yes | no |
| Rate limit events | yes | no | no |
| Cost estimate | yes | no | no |
| Sandboxing | no | yes | no |
| Permission modes | yes | yes | no |
| MCP | yes | yes | no |
| Hooks | yes | no | no |
| Sign-in status | yes | yes | no |

## Failure classification

Failures are classified from structured events first and from the error text second: usage limit, rate limit, authentication, network, provider outage, unsupported option, permission, invalid output, crash, timeout, cancelled, not installed. The first four are transient (the run waits without consuming attempts); authentication, missing installations and unsupported options stop the run; everything else is a failed attempt.

## The final report

The prompt asks every agent to end with:

````
```agent-runner-result
{"status": "completed", "summary": "...", "blocker": "...", "follow_up": ["..."]}
```
````

`follow_up` titles become proposed requirements for a human to review; they are never scheduled automatically.

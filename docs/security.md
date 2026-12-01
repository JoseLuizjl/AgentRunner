# Security model

Agent Runner starts processes that change code on your machine, reads repositories you may not fully trust, and serves a local web interface. This page lists the threats considered and the controls in place.

## Trust boundaries

| Source | Trusted? | Handling |
|---|---|---|
| Your CLI commands and `config.toml` | Yes | Executed as given. |
| `.agent-runner/project.toml` in a repository | Only after `project trust --yes` | Verification commands run only if the file's content hash matches the trusted hash. Any edit revokes trust. |
| Repository files, documents, issues, imported specifications | No | Indexed and shown as data. Agent instruction files are referenced in prompts as the repository's instructions, not as Agent Runner's. Imported requirements stay `proposed`. |
| Agent output and reports | No | Parsed defensively; claims never complete work without verification; follow-up proposals need human review. |
| MCP and hook input | Local agents | Limited to registered projects; tools cannot run arbitrary commands, only the trusted verification gates. |

## Process execution

- Agents run through their own CLIs with their own permission systems: Claude Code in `acceptEdits` mode with only the trusted verification commands pre-approved, Codex in its `workspace-write` sandbox. Planning sessions use read-only modes.
- Agent Runner never passes `--dangerously-skip-permissions` or Codex's bypass flags. You can opt into broader modes in `config.toml` at your own risk.
- Git worktrees and the working directory are not security boundaries. Running an agent on a repository means trusting that agent with your user account's access.
- Sessions have timeouts; stop requests and timeouts terminate the whole process tree.
- Commands are run with argument vectors, not shell strings, except verification commands, which are shell commands by design and gated by trust.

## Local dashboard

- Binds to `127.0.0.1` only; other host settings are refused.
- Requires the per-process token (exchanged for an HttpOnly, SameSite=Strict cookie) for every API call.
- Rejects requests whose `Host` header is not the bound loopback address, which blocks DNS rebinding.
- Accepts only GET and HEAD; there are no write endpoints.
- Sends a strict Content-Security-Policy (no inline scripts or styles, no third-party origins), `X-Frame-Options: DENY`, `nosniff` and `no-referrer`.
- Serves documents only if they are indexed for the project and resolve inside the project directory; path traversal is rejected. Markdown is rendered without HTML, and links are limited to http and https.
- GitHub data is read from the local cache; the browser never triggers network calls with your credentials.

## Credentials and privacy

- Agent Runner stores no credentials. Coding agents and the GitHub CLI keep their own sign-in.
- Claude Code transcripts are read by the hook for statistics (model, token usage, edited files) and are not copied.
- Session logs and verification output are passed through secret redaction (GitHub, OpenAI and Anthropic style keys, Slack tokens, AWS access keys, Google API keys, bearer tokens, private keys and `key=value` secrets) before being written.
- Git remote URLs are stored and displayed without embedded credentials.
- No telemetry. Nothing leaves your machine except what your agents and `gh` do on their own.
- `agent-runner memory export`, `agent-runner export` and `agent-runner data backup` give you your data; `project remove --yes` and `memory forget` delete it.

## Reporting vulnerabilities

See [SECURITY.md](../SECURITY.md).

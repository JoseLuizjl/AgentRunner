# Security model

Agent Runner starts processes that change code on your machine, reads repositories you may not fully trust, and serves a local web interface. This page describes what it trusts and how it protects the rest. To report a vulnerability, see [SECURITY.md](../SECURITY.md).

## What is trusted

Your own commands and `config.toml` are trusted and executed as given.

Project configuration in Agent Runner's config directory is yours, so its commands run as given. A `.agent-runner/project.toml` inside a repository comes with the repository, so its verification commands only run after you approve the file's exact content with `agent-runner project trust --yes`. Any change to the file withdraws the approval.

Everything else from a repository (source files, documents, issues, imported specifications) is treated as data. It is indexed and shown, and the repository's agent instruction files are passed to agents as the repository's instructions, not Agent Runner's. Imported requirements are stored as `proposed` and are never scheduled as work on their own.

Agent output is parsed defensively and is never enough to complete a task on its own. Follow-up work an agent suggests is saved as a proposed requirement, not scheduled.

MCP and hook requests come from local agents. They are limited to registered projects, and the only commands they can trigger are the project's trusted verification commands.

## Running agents

Agents run through their own CLIs and permission systems: Claude Code in `acceptEdits` mode with only the trusted verification commands pre-approved, Codex in its `workspace-write` sandbox. Planning sessions use read-only modes. Agent Runner never passes `--dangerously-skip-permissions` or Codex's bypass flags; you can configure broader modes yourself in `config.toml`.

Neither the working directory nor a git worktree is a security boundary. Running an agent on a repository gives it your user account's access.

Sessions have timeouts, and stopping a run or hitting a timeout terminates the agent's whole process tree. Processes are started with argument lists rather than shell strings, except verification commands, which are shell commands by design and gated by trust.

## Dashboard

The server binds to `127.0.0.1` only and refuses other hosts. Every API call needs the per-process token, which the browser keeps in an HttpOnly, SameSite=Strict cookie. Requests with a `Host` header other than the bound loopback address are rejected, which blocks DNS rebinding. Changes go only to `/api/` and also need an `X-Agent-Runner-Request: 1` header, which a page on another site can't send without a CORS preflight this server never answers, plus a matching `Origin` and `Sec-Fetch-Site: same-origin` when the browser sends them. The write endpoints cover registering a project from an absolute folder path (indexed, never written to), editing project names and descriptions, archiving and restoring projects, removing a project's records (the request must repeat the project's slug, and the folder is never touched), creating and editing milestones, creating and editing tasks, setting a task to pending, blocked or cancelled, and starting, pausing, resuming or stopping runs. They refuse to change a task an agent holds, and none of them marks a task completed. Starting and resuming runs launch `agent-runner start --detach` or `resume --detach` as a separate process with the provider, task and milestone checked against the configuration and the database first and passed as individual arguments, never through a shell, so a run started from the dashboard has exactly the permissions and trust checks of one started from the terminal.

Responses carry a strict Content-Security-Policy (no inline scripts or styles, no third-party origins), `X-Frame-Options: DENY`, `nosniff` and `no-referrer`. Documents are served only if they are indexed for the project and resolve inside its directory. Markdown is rendered without HTML, and only http and https links are kept. GitHub data comes from the local cache, so opening the dashboard never makes network requests with your credentials.

## Credentials and data

Agent Runner stores no credentials; the agents and the GitHub CLI keep their own sign-in. Session logs, the agent activity shown on session pages and verification output go through secret redaction before they are written (GitHub, OpenAI and Anthropic keys, Slack tokens, AWS access keys, Google API keys, bearer tokens, private keys and `key=value` secrets). Git remote URLs are stored and shown without embedded credentials. Claude Code transcripts are read for statistics only and not copied.

There is no telemetry. Agent Runner itself sends nothing over the network; your agents and `gh` make their own connections.

`agent-runner export`, `agent-runner memory export` and `agent-runner data backup` give you your data, and `agent-runner project remove --yes` and `agent-runner memory forget` delete it.

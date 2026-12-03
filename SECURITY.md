# Security Policy

## Supported versions

Agent Runner has not had a release yet. Fixes land on `main`.

## Reporting a vulnerability

Please report vulnerabilities through [GitHub's private vulnerability reporting](https://github.com/JoseLuizjl/AgentRunner/security/advisories/new) (Security tab, "Report a vulnerability"). Don't open public issues or pull requests for security problems.

Include the commit or version you tested, your operating system, steps to reproduce and what an attacker could do. You'll get a reply in the advisory, and the fix will be coordinated there before anything is made public.

## Scope

Reports are most useful in these areas:

- verification commands from a repository running without `agent-runner project trust --yes`
- reaching the dashboard API from another origin, another host name or without the session token
- reading files outside a registered project through the dashboard, the MCP server or context retrieval
- secrets ending up unredacted in logs, the database or exports
- one project's data leaking into another

Agent Runner starts coding agents with your user account's permissions, so what an agent can do once you run it on a repository is out of scope. [docs/security.md](docs/security.md) describes the threat model and existing controls.

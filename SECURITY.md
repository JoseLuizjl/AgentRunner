# Security policy

## Reporting a vulnerability

Report vulnerabilities privately through GitHub's [private vulnerability reporting](https://github.com/JoseLuizjl/AgentRunner/security/advisories/new) (Security tab → "Report a vulnerability"). Please do not describe vulnerabilities in public issues, pull requests or discussions.

Include the version or commit, your operating system, steps to reproduce, and the impact you observed.

You can expect an acknowledgement within a week. Fixes are released as soon as practical, and reporters are credited unless they prefer otherwise.

## Supported versions

Agent Runner has not had a release yet; security fixes go to `main`.

## Scope

Of particular interest:

- running commands from an untrusted repository without `project trust`;
- reaching the local dashboard API from another origin or without the token;
- reading files outside a registered project through the API, MCP tools or context retrieval;
- secrets written to logs, the database or exports without redaction;
- cross-project data access.

The threat model and existing controls are described in [docs/security.md](docs/security.md).

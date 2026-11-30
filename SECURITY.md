# Security policy

## Reporting a vulnerability

Please do not describe vulnerabilities in public issues. Open an issue titled "Security contact request" without any details, and the maintainer will set up a private channel with you. Then share the version or commit, steps to reproduce, and the impact you observed.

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

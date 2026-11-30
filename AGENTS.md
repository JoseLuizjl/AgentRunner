# Notes for coding agents

- Rust workspace; see `docs/architecture.md` for crate responsibilities and dependency direction (`core` has no I/O).
- Before finishing: `cargo fmt --all`, `cargo clippy --workspace --all-targets` (CI treats warnings as errors), `cargo test --workspace`.
- Dashboard changes: `cd apps/dashboard && npm run build && npm test`. No inline styles (the server's CSP forbids them).
- Tests must not need a model, network access or the real data directory; set `AGENT_RUNNER_HOME` to a temporary directory.
- Agent output is never evidence. Do not add paths that complete tasks or mark features verified from an agent's claim.
- Keep comments rare and only for non-obvious decisions. Conventional Commits; no AI attribution in commits or pull requests.

# Notes for coding agents

- Rust workspace. Crate responsibilities and dependency direction are in `docs/architecture.md`; `core` has no I/O.
- Before finishing, run `cargo fmt --all`, `cargo clippy --workspace --all-targets` (CI fails on warnings) and `cargo test --workspace`.
- Dashboard changes: `cd apps/dashboard && npm run build && npm test`. No inline styles; the server's CSP blocks them.
- Tests must not need a model, network access or the real data directory. Set `AGENT_RUNNER_HOME` to a temporary directory.
- Agent output is never evidence. Don't add code paths that complete tasks or mark features verified because an agent said so.
- Comments only for non-obvious decisions. Conventional Commits. No AI attribution in commits or pull requests.
- Follow `docs/style.md` for docs, commit messages, pull requests, CLI output and dashboard text. Check every command, flag and path you document against the code.

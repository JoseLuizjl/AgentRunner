# Contributing

Thanks for helping. Issues and pull requests are welcome; for larger changes, open an issue first so the approach can be discussed.

## Development setup

Requirements: Rust 1.88+ (stable), Git, and Node.js 22+ if you work on the dashboard.

```sh
cargo build
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --all

cd apps/dashboard && npm ci && npm run build && npm test
```

Tests never need a model or network access: the engine uses a deterministic in-process agent, and CLI tests use a scripted command provider. Use `AGENT_RUNNER_HOME=<dir>` to try the CLI without touching your real data.

## Project layout

See [docs/architecture.md](docs/architecture.md). Keep the dependency direction: `core` has no I/O; `store`, `config`, `process`, `git`, `discovery` and `providers` build on it; `engine` composes them; `server` and the CLI are the outer layer.

## Guidelines

- Prefer deterministic code over model calls. Use an agent only where judgment is actually required.
- Agent claims are never evidence. Anything that marks work as done needs verification or an explicit human action.
- Add or update tests with every behavior change. Bug fixes start with a failing test when feasible.
- Keep pull requests focused, and describe what you verified and how.
- Do not commit secrets, local databases, session logs or generated assets (`apps/dashboard/dist`).
- Source code is self-explanatory by design; comments are reserved for non-obvious decisions.

## Commits and pull requests

- Branch from `main` (`feat/...`, `fix/...`, `docs/...`).
- Use [Conventional Commits](https://www.conventionalcommits.org/): `feat(engine): ...`, `fix(store): ...`.
- `main` keeps a linear history; pull requests are merged by rebase or squash after CI passes on Linux and Windows and review threads are resolved.

## Adding a provider

Implement the `Adapter` trait in `crates/providers` (invocation, event parser, capabilities, optional sign-in check), register it in `adapter_for`, and add parser tests from a recorded and sanitized event stream. Do not claim support in the README until a real end-to-end run has been validated.

# Contributing

For anything larger than a small fix, open an issue first so we can agree on the approach.

## Setup

You need Rust 1.88+ and Git, plus Node.js 22+ if you touch the dashboard.

```sh
cargo build
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --all
```

For the dashboard:

```sh
cd apps/dashboard
npm ci
npm run build
npm test
```

CI runs the Rust checks on Linux and Windows with warnings treated as errors, so run clippy before pushing.

Tests never need a model or network access: the engine is tested with a scripted in-process agent and the CLI with a command provider. To try the CLI without touching your real data, point `AGENT_RUNNER_HOME` at a scratch directory.

## Code

Crate boundaries and the dependency direction are described in [docs/architecture.md](docs/architecture.md). In short: `core` has no I/O, `engine` composes the lower crates, and the CLI and `server` sit on top.

Some rules that matter more than style:

- Prefer deterministic code to model calls. Use an agent only where judgment is actually needed.
- An agent's report is never evidence. Anything that marks work as done needs passing verification or an explicit action by the user.
- Every behavior change comes with tests. For bug fixes, start with a failing test when you can.
- Keep comments for decisions that aren't obvious from the code.
- Don't commit secrets, local databases, session logs or `apps/dashboard/dist`.

To add a provider, implement the `Adapter` trait in `crates/providers`, register it in `adapter_for`, and add parser tests based on a real, sanitized event stream. Don't document it as supported until a real run has worked end to end.

## Commits and pull requests

Branch from `main` using `feat/`, `fix/`, `docs/` and similar prefixes, and write commits in [Conventional Commits](https://www.conventionalcommits.org/) form, for example `fix(store): retry busy opens`. Explain why in the body when it isn't obvious.

Keep pull requests focused on one change and say how you tested it. `main` has a linear history: pull requests are merged by rebase or squash once CI passes and review threads are resolved.

Writing conventions for docs, commits, issues and user-facing text are in [docs/style.md](docs/style.md).

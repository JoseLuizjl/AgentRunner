# Troubleshooting

Start with `agent-runner doctor` and `agent-runner provider doctor <name>`.

**"... is not inside a registered project"** (exit code 3). Run `agent-runner project add .` or pass `--project <slug>`.

**A run stops with `permission_required`.** `.agent-runner/project.toml` changed since you trusted it, or was never trusted. Run `agent-runner project trust` to see its commands, then `agent-runner project trust --yes` if you approve them.

**A run stops with `authentication_required`.** Sign in with the provider's own CLI (`claude auth login`, `codex login`), then `agent-runner resume`.

**Tasks keep failing with "no repository changes were observed" or "did not report completion".** The agent finished without changing anything and without a result block. Check the prompt and log with `agent-runner session show <id>` and `agent-runner session log <id>`; tighten the task's acceptance criteria; add verification commands so completion can be proven.

**The agent says it could not run the tests.** With Claude Code, only the trusted verification commands are pre-approved. That is enough for Agent Runner to verify the work; if the agent needs other commands, set `providers.claude.permission_mode` or add them through `providers.claude.extra_args` (for example `--allowedTools`).

**A run is `waiting`.** The provider reported a usage limit or outage. `agent-runner status` shows when it resumes. Make sure the daemon runs (`agent-runner daemon status`), or resume manually with `agent-runner resume`.

**A run is `interrupted` after a reboot or crash.** Resume it with `agent-runner resume`, or set `runs.auto_resume_after_restart = true` so the daemon resumes such runs.

**"run ... is running (another process is executing it)".** Another process holds the run and its heartbeat is fresh. If that process is gone, wait two minutes for the heartbeat to expire and resume again.

**The dashboard says the session expired.** Each `agent-runner dashboard` process has its own token. Use the link it printed.

**The dashboard shows only "assets are not part of this build".** Build `apps/dashboard` before building the binary (see [dashboard.md](dashboard.md)).

**GitHub commands fail.** Run `gh auth status`. Private repositories need a token with `repo` scope. Without network access, the last synced data is shown with a warning.

**Database errors.** `agent-runner data check` runs an integrity check. Restore a copy from the backups directory if needed (`agent-runner data paths`). Set `AGENT_RUNNER_LOG=debug` and `-vv` for more detail.

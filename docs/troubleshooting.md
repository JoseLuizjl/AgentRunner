# Troubleshooting

Start with `agent-runner doctor` and `agent-runner provider doctor <name>`. For more detail on any command, add `-vv` or set `AGENT_RUNNER_LOG=debug`.

**"... is not inside a registered project" (exit code 3)**
Run `agent-runner project add .` in the project, or pass `--project <slug>`.

**A run stops with `permission_required`**
The repository's `.agent-runner/project.toml` was never approved or has changed since. Look at it with `agent-runner project trust`, then approve it with `agent-runner project trust --yes`.

**A run stops with `authentication_required`**
Sign in with the agent's own CLI (`claude auth login` or `codex login`) and run `agent-runner resume`.

**Tasks fail with "no repository changes were observed" or "did not report completion"**
The agent ended without changing anything and without a result block. `agent-runner session show <id>` and `agent-runner session log <id>` show the prompt and what happened. Sharper acceptance criteria help, and so do verification commands, which let Agent Runner decide completion without relying on the agent's report.

**Codex sessions report OS error 1312, Credential Manager failures or no GitHub access**
These come from the Codex sandbox, not from Agent Runner (see [Codex](providers.md#codex)); `agent-runner doctor` shows which sandbox settings apply. Agent Runner runs verification outside the sandbox and treats these blockers accordingly. If a task really needs network access inside the session, set `sandbox_workspace_write.network_access = true` in your Codex configuration.

**The agent says it couldn't run the tests**
Claude Code runs with only the project's verification commands pre-approved. That's enough for Agent Runner to verify the work. If the agent needs other commands, change `providers.claude.permission_mode` or pass `--allowedTools` through `providers.claude.extra_args`.

**A run is `waiting`**
The provider hit a usage limit or is unavailable. `agent-runner status` shows when the run resumes. The daemon does that automatically (`agent-runner daemon status`), or you can run `agent-runner resume` yourself.

**A run stays `interrupted` after a reboot or crash**
The daemon resumes interrupted runs if it is running, so install it to start at login with `agent-runner daemon install --yes`. A run interrupted three times without progress is left for you to resume with `agent-runner resume`.

**"run ... is running (another process is executing it)"**
Another process still holds the run. If that process is gone, wait two minutes for its heartbeat to expire and try again.

**The dashboard says the session expired**
Each `agent-runner dashboard` process uses its own token. Open the address it printed.

**The dashboard only says the assets aren't part of this build**
Build `apps/dashboard` before building the binary; see [dashboard.md](dashboard.md).

**GitHub commands fail**
Check `gh auth status`. Private repositories need a token with `repo` scope. Without network access the last synced data is shown, with a warning.

**Database errors**
`agent-runner data check` runs an integrity check. Backups made with `agent-runner data backup` are in the directory shown by `agent-runner data paths`.

# Writing style

These conventions apply to the README and docs, issues, pull requests, commit messages, the changelog, CLI output and dashboard text.

Write the way you would explain the tool to another developer: plain English, short sentences, the specific thing rather than a general statement about it. Lead with what the reader needs to do or know. If a sentence would be true of any project ("this ensures a robust experience"), delete it.

Prefer prose and examples to structure. Use a heading when a document has sections someone would jump to, a list when the items are genuinely parallel, and a table only for reference data with several columns. Bold is for the occasional warning, not for emphasis in every paragraph. No emoji.

Say each thing once, in the place readers will look for it. The README covers what the tool does, how to install it and how to start; details belong in `docs/`. Link instead of repeating.

Be accurate before being complete. Every command, flag, path and default you mention must exist in the current code; run it if you're unsure. Don't describe planned work as available, and state limitations where they matter, next to the feature they affect.

Specific cases:

- Commit messages: Conventional Commits, imperative summary under about 72 characters, and a body that explains why when the change isn't obvious. No AI attribution or tool signatures.
- Pull requests: what changed and why, how it was tested (commands and results), risks or compatibility notes if there are any, and the issue it closes. Skip sections that would be empty.
- Issues: the current behavior, the expected behavior, and how to reproduce it or what evidence you have.
- Changelog: one line per user-visible change, written for users, not a list of commits.
- CLI messages: say what happened and what to do next, lower case and without a trailing period for status lines, for example `waiting until 2026-12-03 14:00 UTC (usage limit); the daemon resumes it automatically`. Errors name the object and the fix, like `storefront has verification commands that have not been approved since it last changed; review it and run agent-runner project trust`.
- Dashboard copy: short labels, sentence case, the same terms as the CLI (task, run, session, verified). Empty states say what would appear and how to get it there.

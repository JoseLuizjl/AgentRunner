# Dashboard

```sh
agent-runner dashboard            # starts the server and opens your browser
agent-runner dashboard --no-open  # only prints the address
```

The dashboard works on the same database the CLI uses: projects, each project's overview, tasks with their history and verification evidence, roadmap and features, repository state, documents, memory and prompts, agent sessions and recent activity. It refreshes on its own while runs progress.

The task list, board and roadmap share one filter syntax: plain words match keys, titles and labels, and `status:`, `priority:`, `label:`, `agent:` and `milestone:` (or `phase:`) narrow by field, for example `status:blocked phase:audit`. The board scrolls sideways on narrow windows and shows the first 40 cards of each column until you ask for more. Roadmap tasks on the critical path are marked. The Dependencies tab groups open tasks under each direct prerequisite, starting with the prerequisite that has the most open dependents. Completed and cancelled tasks are excluded. The Instructions tab under Knowledge shows which agent instruction files a provider reads on its own and what Agent Runner adds to task prompts.

The Sessions view groups loaded sessions by provider and model. Token totals include sessions with both input and output counts. Cost totals include reported prices, including zero. Each total shows how many sessions supplied the data. Provider estimates can differ from billed amounts.

A session page lists what the agent reported, in order: its messages, commands with their output and exit code, other tool calls, edited files, errors and limit warnings. While the session runs, new steps appear as they are recorded, and reopening the page picks up where it left off. Providers report different things: Codex sends a command's output and exit code with it, Claude Code sends output afterwards and marks failures without an exit code, and Antigravity sends neither, so the page says when something wasn't reported instead of filling it in. Sessions started from the agent itself through the integration record only their start, end and token use. Output is redacted and trimmed to its last 4,000 characters before it is stored.

When a task session ends, its page shows the files it changed with line counts, and each file opens to its diff. Agent Runner records the Git tree of the working directory when the session starts and ends and compares the two, so the diff includes edits made in the same directory while the session ran, and it stays available after an isolated worktree is removed. The trees are stored in the repository's object database without a ref, so `git gc` can prune them after its expiry period (two weeks by default); the page then lists the changed files without a diff. Sessions recorded before this version show only the file list.

You can add a project by its folder path (Agent Runner reads the folder to index it and writes nothing into it), change a project's name and description, archive, restore or remove it, create and rename milestones on the roadmap and move tasks between them, create and edit tasks, mark a task blocked with a reason, reopen or cancel it, and start, pause, resume or stop runs from the project overview. Starting a run asks for the agent, which tasks to work on (the next ready ones, specific tasks or a milestone), the [execution mode](autonomous-runs.md#execution-modes), an optional task limit and whether to work in a separate worktree; the dashboard runs `agent-runner start --detach` with those options and shows the equivalent command. A second run in the same checkout is refused while one is working; isolated runs can run alongside it. A task an agent is working on can't change status until its run stops, and completing a task by hand stays a CLI command (`task done --verify`). Closing the page or stopping the server has no effect on running work.

Archiving and removal are in a project's Edit details dialog. An archived project is listed under Archived projects, keeps its tasks and history, and can't start runs until it is restored. Removing deletes its records from Agent Runner after you type its slug; files in the project folder are never touched. Both wait until the project's runs have finished.

## Access

The server listens on `127.0.0.1` only, on `dashboard.port` (43871) or the next free port, and prints the address it ended up using. That address carries a token for this server process; opening it stores the token in an HttpOnly cookie and removes it from the URL. Links from an earlier `agent-runner dashboard` don't work after a restart.

## Building from source

The dashboard is embedded into the binary when `apps/dashboard/dist` exists at build time:

```sh
cd apps/dashboard
npm ci
npm run build
cd ../..
cargo build --release
```

A binary built without it still serves the API and shows how to build the assets.

## Working on the dashboard

Start a server, then run Vite against it with the token from the printed address:

```sh
agent-runner dashboard --no-open
cd apps/dashboard
AGENT_RUNNER_URL=http://127.0.0.1:43871 AGENT_RUNNER_TOKEN=<token> npm run dev
```

`npm test` runs the unit tests. `node scripts/smoke.mjs "<dashboard url>" <out-dir> [routes...]` opens each route in light and dark mode in an installed Edge or Chrome, fails on page or console errors and saves screenshots.

The interface follows the project's Figma design. Fonts (Schibsted Grotesk and IBM Plex Mono, both OFL) are bundled, and the theme follows the system unless you pick one in Settings.

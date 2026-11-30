# Dashboard

```sh
agent-runner dashboard            # opens the browser
agent-runner dashboard --no-open  # prints the address only
```

The dashboard is an optional, read-only view of the same database the CLI uses. It shows projects, each project's overview, tasks (list, board and detail with evidence and history), roadmap phases and features, repository state, knowledge (documents, memory, prompts and search), sessions, activity and settings. It updates live while runs progress.

It does not start agents or change data. Buttons such as "New task" or "Decide" show the CLI command to run instead. Closing the browser or the server never affects running work.

## Address and access

The server listens on `127.0.0.1` only, on `dashboard.port` (43871 by default) or the next free port, and prints the address it actually uses. The printed link contains a one-time token for that server process; opening it sets an HttpOnly, SameSite=Strict cookie and removes the token from the address. A link from an earlier server process does not work.

## Building the assets

Release builds embed the dashboard. When building from source:

```sh
cd apps/dashboard
npm ci
npm run build      # type-checks and writes dist/
cd ../..
cargo build --release
```

A binary built without `dist/` still serves the JSON API and explains how to build the assets.

## Development

Run the server, then the Vite dev server with its token:

```sh
agent-runner dashboard --no-open                # note the token in the printed URL
cd apps/dashboard
AGENT_RUNNER_URL=http://127.0.0.1:43871 AGENT_RUNNER_TOKEN=<token> npm run dev
```

`npm test` runs the unit tests. `node scripts/smoke.mjs "<dashboard url>" <out-dir> [routes...]` loads each route in light and dark mode through an installed Edge or Chrome (via `playwright-core`), fails on page or console errors, and saves screenshots.

## Design

The interface follows the Agent Runner Figma design: Schibsted Grotesk and IBM Plex Mono (bundled, OFL-licensed), a single accent color, light and dark themes following the system preference or the choice in Settings, and layouts for 1440, 1280 and 1024 pixel widths.

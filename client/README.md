# Nier client

Desktop client (Tauri 2 around a React + TypeScript + Vite front-end) for the Nier backend.
The look follows mockup a8 (`~/claude/issues/cc_interface/out/mockup-a8.html`): tokens in
`src/tokens.css`, mockup styles ported to `src/app.css`, components in `src/components/`.

## Build, run, test

- `npm install`, then `npm run check` (types), `npm test` (vitest, pure logic and adapters),
  `npm run lint:colors` (no raw hex in `.tsx`), `npm run build` (type check, then `dist/`).
- Browser development against the fake server: `npm run fake` (port 7341, `FAKE_AUTO=0` stops
  the scripted working agent), then `VITE_API_TARGET=http://127.0.0.1:7341 npm run dev`. Against
  the real backend: `nier serve`, then `npm run dev` (proxies `/api` to 127.0.0.1:7340).
- `npm run e2e`: Playwright at 1440x900 and 393x852 against `dist/` served by the fake server
  (it builds first). Scenarios carry their plan ids (`UC-nier-1`, `2`, `4`, `6`).
- Screenshots for visual checks: `npx tsx dev/shots.ts /tmp/shots` (fake server running).
- Desktop app: `npm run tauri build` (needs webkit2gtk-4.1) or `npm run tauri dev`. The app talks
  to `http://127.0.0.1:7340` through the Tauri HTTP plugin (no CORS) and sends the token of
  `$XDG_STATE_HOME/nier/client-token` (default `~/.local/state/nier/client-token`, read by the
  `client_token` command) as the header `X-Nier-Client`.
- Launcher entry (Hyprland and other desktops): after a build, `deploy/install-desktop.sh [debug|release]`
  (default `debug`) links the binary to `~/.local/bin/nier-client`, the icons to
  `~/.local/share/icons/hicolor/<size>/apps/nier.png` and writes `deploy/nier.desktop` (with the `Exec` path of the link filled in) to
  `~/.local/share/applications/`. It is idempotent; rerun after the binary path changes. The
  window class is the Tauri identifier `dev.wuling.nier` (`StartupWMClass`; check it with
  `hyprctl clients -j` if the taskbar icon is missing). The icon source is
  `src-tauri/icons/nier-icon.svg`; regenerate the set with `npx tauri icon src-tauri/icons/nier-icon.svg`
  and delete the `android/`, `ios/`, `Square*` and `StoreLogo` files it adds.
- Header: topic slots show one row (1 to 10); the second row (11 to 20) appears only when one of
  those slots holds a topic.

## Architecture

- `src/api/`: `client.ts` (routes of `api.yaml`), `stream.ts` (SSE over fetch, reconnect),
  `adapt.ts` (wire shapes to the client model), `pending-routes.ts` (only routes the plan names
  that `api.yaml` still lacks: agent task list, background command).
- `src/logic/`: pure, unit-tested rules (keys, slot assignment, prompt form, batching outbox,
  event grouping, triage, thread state derivation).
- `src/store/`: one store (`store.ts`), `actions.ts` (every write and the stream handler).
- `src/components/`: one component per element, screens compose them; `src/keyboard.ts` is the
  single global key handler.
- `dev/fake-server.ts`: serves the same API with scripted data, a simulated working agent with
  sub-agents, and `/dev/*` hooks for tests.

## Conventions

- Colors, sizes, fonts only through tokens (`src/tokens.css`); both themes pass the mockup's
  contrast choices. Source Sans 3 is bundled (`@fontsource`), nothing loads from the network.
- Thread state (needs you, working, your turn, idle) is derived on the client from open blocking
  items, the worker state of the stream and the turn flag of `GET /api/workers`.
- Live activity (verb, elapsed, tools) is derived from the thread's events and its worker state;
  tokens are not available from the API yet.
- A selected answer is never sent at once: blocking answers go with "Send answers"; others are
  selected on the server (outbox) and go with the next message or "Send now".
- Wire shapes of `api.yaml` win over the plan; anything the client needs that `api.yaml` lacks is
  declared only in `src/api/pending-routes.ts` and `src/api/types.ts` extension kinds.

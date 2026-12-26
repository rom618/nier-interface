# Nier client

Desktop client (Tauri 2 around a React + TypeScript + Vite front-end) for the Nier backend.
The look follows mockup a8 (kept outside this repo): tokens in
`src/tokens.css`, mockup styles ported to `src/app.css`, components in `src/components/`.

## Build, run, test

- `npm install`, then `npm run check` (types), `npm test` (vitest, pure logic and adapters),
  `npm run lint:colors` (no raw hex in `.tsx`), `npm run build` (type check, then `dist/`).
- Browser development against the fake server: `npm run fake` (port 7341, `FAKE_AUTO=0` stops
  the scripted working agent), then `VITE_API_TARGET=http://127.0.0.1:7341 npm run dev`. Against
  the real backend: `nier serve`, then `npm run dev` (proxies `/api` to `$VITE_API_TARGET`, else
  `http://$NIER_HTTP`, else 127.0.0.1:7340).
- `npm run e2e`: Playwright at 1440x900 and 393x852 against `dist/` served by the fake server
  (it builds first). Scenarios carry their plan ids (`UC-nier-1`, `2`, `4`, `6`). `E2E_PORT` moves the fake
  server off 7341 when two runs overlap.
- Screenshots for visual checks: `npx tsx dev/shots.ts /tmp/shots` (fake server running).
- Desktop app: `npm run tauri build` (needs webkit2gtk-4.1; `-- --no-bundle` skips the packages) or `npm run tauri dev`.
  Never a plain `cargo build` in `src-tauri/`: that binary embeds no front-end and loads the
  `devUrl` (`localhost:5173`), so the window shows "Connection refused" (2026-12-02); `build.rs`
  makes such a release build fail. One window per
  user session: launching it again focuses the open window (`tauri-plugin-single-instance`, keyed on
  the identifier over the user's session bus, so rom and work each get their own). Each user runs
  their own Nier, so the port is not fixed. The app resolves the backend address with the
  `client_http` command: env `NIER_HTTP` (the variable the backend uses, `host:port`), else
  `~/.config/nier/client.json` `{"http": "127.0.0.1:7341"}`, else `127.0.0.1:7340`. The CSP and the
  http capability allow 127.0.0.1:7340 (rom) and 127.0.0.1:7341 (work); another port needs both
  edited (`src-tauri/tauri.conf.json`, `src-tauri/capabilities/default.json`). The web build uses
  relative URLs and needs none of this. The app talks to that address through the Tauri HTTP plugin
  (no CORS), has `dragDropEnabled: false` so files can be dropped on the Files tab, and sends the token of
  `$XDG_STATE_HOME/nier/client-token` (default `~/.local/state/nier/client-token`, read by the
  `client_token` command) as the header `X-Nier-Client`.
- Launcher entry (Hyprland and other desktops): after a build, `deploy/install-desktop.sh [debug|release]`
  (default `debug`) links the binary to `~/.local/bin/nier-client`, copies the icons to
  `~/.local/share/icons/hicolor/<size>/apps/nier.png` (copies, not links: links broke when the
  source tree moved) and writes `deploy/nier.desktop` (with the `Exec` path of the link filled in) to
  `~/.local/share/applications/nier-client.desktop` (named after the window class: the bar's
  workspace icons look the entry up by that name). It is idempotent; rerun after the binary path changes. The
  window class is the binary name `nier-client` (not the Tauri identifier; `StartupWMClass`; check it with
  `hyprctl clients -j` if the taskbar icon is missing). The icon source is
  `src-tauri/icons/nier-icon.svg`; regenerate the set with `npx tauri icon src-tauri/icons/nier-icon.svg`
  and delete the `android/`, `ios/`, `Square*` and `StoreLogo` files it adds.
- Self-update (desktop app): the UI is embedded in the binary, so an open window keeps its old bugs until it restarts. No version marker is written: the app looks at the file behind `~/.local/bin/nier-client` (the launcher link, `NIER_CLIENT_BIN` overrides); when it resolves to the path the window runs from and is another file (device and inode differ from `/proc/self/exe`) or was modified after the window started, and is at least 5 s old (a copy in progress is not taken), it is a new version. Kernels since 6.11 no longer refuse writes to a running binary, and the linker rewrites `target/release/nier-client` in place (same inode, new mtime), so a window run straight from the build output saw neither its old mtime test nor an inode change (2026-12-10); run it from an installed copy instead (`bin/install-client` below); the `client_update` command answers, `store/update.ts` asks every 60 s and on each stream `hello`. A newer file means relaunch: at once when the person is idle, else the line "New version installed — Relaunch" (a click relaunches), and an automatic relaunch after 30 s without keyboard, pointer or wheel input (`logic/update.ts` `decideUpdate`, `isBusy`: non-empty composer of the open thread, an answered form, an open modal or a drag are busy; unit tested). `client_relaunch` runs `exec` on the running path (no second process, so the single-instance lock is free). Install a new binary with `bin/install-client` (repo root) after the build: it copies the build to `~/.local/lib/nier/nier-client.tmp`, renames it over `~/.local/lib/nier/nier-client` (a new file, so the running window's file is never touched) and points the launcher link there; never point the launcher at `client/src-tauri/target/release`, where builds rewrite the running file in place. The open thread is saved in localStorage (`nier-thread`) and composer drafts per thread in `nier.drafts`, both written on every change, so a relaunch comes back on the same thread with its draft. The server says its build (`NIER_BUILD_ID`, else the git short hash at build, else `unknown`) and API number (`API_VERSION`, bump it when the client and server stop understanding each other, with `CLIENT_API` in `logic/update.ts`) in `/api/health` and in the first stream event `hello`; a different API number shows the same line (no automatic relaunch: the installed client may be the same one). Server-only changes need nothing in the client.
- Topic list: the Switcher rows show the open item count (amber when something blocks you),
  "not started" for a topic with no session, sort needs you first then last activity, and a
  "Needs you" filter. The open count says "N open items" on hover; the slot number is drawn as a key cap ("In slot N"). On the phone the last line goes under the name so Move to / Unpin do not hide it. Groups: Needs you, Your turn (an unread reply and nothing blocking or working; oldest waiting first, `byWaiting` on `waitingSince`), Working, Recent, Paused, Done, Archived (search only). Text that matches no topic name also searches all conversations (`GET /api/search/all`): a "Search in all conversations" section lists topic › thread, date and snippet, and Enter opens the thread on that message (UC-history-13). This is the macro TODO list; there is no To do screen. The per-topic list
  (`LaterList`) groups Later and Checks, shows "from <page>" for imported items and can dismiss.
- File links (`logic/markdown.ts` `topicPath`): a path in a reply becomes a link to the Files tab when it is relative (`in/ out/ pending/ work/ tmp/ scratch-out/`), absolute under the topic folder or its scratch, or `~/` form of either (scratch `out/` maps to `scratch-out/`); the topic view carries `folder`, `scratch` and `home` for this. Other topics' paths, `..` and anything else stay plain text.
- Files tab (side column next to Agents, opened by the "files" chip): Outputs (`dir=outputs`: `out/` and `scratch-out/` merged, newest first; entries not backed up carry a grey "not backed up" mark), `in/`
  with a drop zone and file picker (a name that exists asks before replacing), `work/` (scratch, not backed up) folded.
  html previews in a sandboxed iframe that runs their scripts in an opaque origin (no access to Nier, its cookies or its API), markdown and images in a viewer, all
  fetched through the same transport as the API (the iframe cannot send the client header).
  "Open on desktop" calls the folder open route and says when the Nier machine has no display.
- Notifications (desktop app): `store/notify.ts` (installed by `App`) checks every 5 s with `logic/notify.ts` `dueNotes` (unit tested) and sends through `@tauri-apps/plugin-notification`; prefs `notify` (default on) and `notifyAfter` (5, 10 or 30 minutes, default 10) in Settings, Notifications (hidden on the web and read-only builds). The first check after load only records what is already waiting.
- Account mark: a pill with the account's initials (`AccountMark`, color by the position of the account in `/api/usage`, tokens `--acct-0..2`) next to the thread title, in the thread menu, in the switcher row and on each usage chip; data from `GET /api/accounts/threads`, polled with the usage.
- Usage meter (`components/UsageMeter.tsx`, `logic/pool.ts`): `/api/usage` and `/api/stats` carry `model`; `accounts` (aether) keeps the per-account chips and the account Stats page, `pool` (ccflare) shows one block "Today N.N% [bar] Week N.N% ● pool" for the family of the open topic's engine and the pool Stats page, which follows the family tab (days split by topic, pool, forecast, that family's topics with model bars that fill in while `pending`), `none` shows no meter and "Usage is off" on Stats. Both Stats pages use the same topic row. Fake server: `POST /dev/usage {"model":"pool"|"accounts", "claude"?: {...}, "pending"?: N}` (the next N `/api/stats` answer without model splits) or `FAKE_USAGE=pool`.
- Topic info (header "..." menu): goal, docs page, markdown notes, saved with PATCH.
- History: "Earlier sessions (N)" above the first live message, folded; a session loads
  200 events at a time, read-only. A terminal session with no imported events yet says "Running in a terminal, shown here once it has been quiet for 10 minutes" with when it last changed (`import_state` of the history route), or that it waits for the next scan.
- Sort: Proposals (topic proposals by action, session group proposals, "Accept all" shows the dry
  run first) and Applied (every applied change with Undo, dry run first). Stats has "Agent writes"
  with the same Undo.
- Header: topic slots show one row (1 to 10); the second row (11 to 20) appears only when one of
  those slots holds a topic. A slot's tooltip names the open thread (its title, or the topic goal when the title repeats the topic name: `topicSubtitle`) and how long the topic has waited for you (`waitingSince`: oldest open blocking item, else the last assistant line of an unread thread in the store, else the topic's `last_activity` when known; computed, never stored, `ageStr`). The age shows in the slot when the slot is 100 px wide or more and always on the phone; the subtitle shows as a second line in one-row mode when the slot is 130 px wide or more (CSS container queries). Keys: `Alt+1`..`0` open slots 1-10 and `Alt+Shift+1`..`0` slots 11-20 from anywhere (also while typing or with a modal open, not during triage; an empty slot opens the switcher to choose what goes there; rom, 2026-12-08: plain digits are characters, « Alt+chiffre »), a printable key or Ctrl+V pressed outside a field, with no modal or menu open, focuses the message box and lands there (`logic/keys.ts` `typesIntoComposer`, `keyboard.ts`; Space on a focused button, `?` with an empty box (help), a question's own keys and the rail's j/k keep their meaning; `c`, `g`, `t` still act where no message box is shown), `Ctrl+1`..`0` and `Ctrl+Shift+1`..`0` move the open topic to that slot (swap when occupied) and pin it (chat view, not in a modal) (`logic/slots.ts` `place`, `placeTopic`); docs `docs/use-cases/slot-keys.md`. `pinSlot` takes the slot index and sends the 1-based number the backend expects.

## Architecture

- `src/api/`: `client.ts` (routes of `api.yaml`), `stream.ts` (SSE over fetch, reconnect),
  `adapt.ts` (wire shapes to the client model).
- Update row (Settings, About): `UpdateRow` asks `GET /api/update` (`{enabled, current, latest?, available, state?}`); nothing shows unless `enabled` (the machine sets `NIER_UPDATE_URL`) and the screen is not read-only. With `available` it shows `Update to <latest>`; a click posts `POST /api/update`, and while the state is `running` the button reads `Updating...` and is disabled and the route is polled every 3 s (a failed poll during the restart is ignored). `failed` and `rolled_back` show `updateLine` under the version. Fake server: `POST /dev/update {enabled, current, latest, available, state}` (reset by `/dev/reset`); spec `e2e/settings.spec.ts` (UC-update-5, UC-update-6); docs `docs/use-cases/update.md`.
- Read-only mode (phone, 2026-12-03): `init()` asks `GET /api/me` (`{read_only, mirror, as_of, host_label}`; a failed call means writable, the server enforces anyway) into `store.readOnly`, `mirror`, `asOf`, `hostLabel`, sets `body.ro` and `api.setReadOnly`. `rawFetch` refuses every non-GET/HEAD locally (`logic/readonly.ts` `blocksWrite`, error 403 "read-only", no request leaves), so a stray key or a missed button cannot write; the Tauri desktop window has `read_only: false` and behaves as before. UI: the Composer renders the prompt (questions stay readable, answer controls hidden by `body.ro` rules at the end of `app.css`, options not clickable) and a line "Read-only on this device" (`#roNote`) instead of the box; `MsgMenu` keeps only copy; Settings drops Sort; Switcher and slot bar lose pin, unpin, drag and the x; `#done`, `#more`, the meta chip, Files upload, rail answer buttons and Reader refresh are hidden by CSS; `markRead` is skipped. In mirror mode a banner (`#mirrorBanner`, `mirrorLine`) says "Copy from HH:MM, <host> is offline" (`as_of` in ms; `host_label` is the server's `NIER_MIRROR_HOST_LABEL`, "the main computer" when unset), `/api/me` is polled every 60 s and a changed `as_of` runs `refresh()` (topics, items, workers, open thread). Fake server: `GET /api/me` answers not read-only; `POST /dev/me {read_only, mirror, as_of, host_label}` switches it (reset by `/dev/reset`; `start(page, {me})` in `e2e/helpers.ts`); spec `e2e/readonly.spec.ts` (UC-phone-6, UC-phone-7).
- Slash commands: the menu is `GET /api/threads/{id}/commands` (`store.commands`, reloaded on thread
  open and when the worker turns warm), never a static list. `logic/commands.ts` routes a typed command:
  client entries (agents, help, rewind, resume, tasks, context, permissions, btw) run locally, server natives
  (compact, clear, status, cost) go to `POST /api/threads/{id}/command` and show the note as a system
  line, everything else (skills, unknown) is sent as text. `marker` events (compact, clear, rewind) draw
  as a centered divider.
- Engines (`logic/engines.ts`, unit tested): `GET /api/engines` at start fills `store.engines` (name to `EngineView`: label, capabilities, models, efforts, defaults); `useCaps()` / `currentCaps()` give the open topic's set. The slash menu drops commands the engine cannot run (`allowedCommands`), `runSlash` answers a typed one with a system line, Ctrl+B needs `background`, Alt+T, the tasks chip and `TaskSection` need `tasks`, the meta chip needs models, effort or statusline and its menu shows only the parts the engine has, the mode tag needs `permission_modes`. Swap markers (`marker` kind `swap`) draw their stored text and the time ("Restarted from a summary at HH:MM", or "Restarted from the record (the previous agent wrote no summary) at HH:MM"); the latest one carries "Resume full context (~N k tokens)" when the engine has `resume` and the marker a session (`POST /api/threads/{id}/resume-full`, `resumeFullContext`: 202 toasts "Resuming with the full context", a 409 (no `resume`, no swapped session, worker busy) toasts "Not resumed: <reason>"). `tool_search` is in the claude-code list but the client ignores it. Fake server: `GET /api/engines` answers the contract lists.
- Creation (`createTopicNamed`, `createThreadNamed` in `store/slices/topics.ts`, `logic/pending.ts`, `components/EnginePick.tsx`; docs `docs/use-cases/creation.md`): the switcher (`#swNew`) and the thread menu (`NewThread`, on every area and task topic; on a task it first asks to make the topic an area, and `createThreadNamed` calls `POST /api/topics/{id}/kind {kind: "area"}` before creating the thread) take the name, then a row of engine chips (`EnginePick`: arrows, digits 1-4, disabled when `models_error` is set and no model is known; the topic's `default_engine` is preselected for a thread, Claude Code for a topic). Creation never waits: a placeholder topic or thread (negative id, `pending: true`, quiet style) is added and opened at once; `POST /api/topics {name, kind, engine, parent_topic?}` runs in the background and on success `moveLocalState` swaps the local id for the real one (events, drafts, forms, last thread, current), on failure the placeholder is dropped, the previous thread reopens, a toast says `Not created: <reason>` and `retryName` gives the name back to the switcher or the thread menu. A message sent to a placeholder thread waits for the creation inside `postLocal` (bubble `sending`). `refresh()` is deferred while a creation runs and `keepPending` keeps placeholders over a fresh list. The topic default changes with `POST /api/topics/{id}/engine` (`changeTopicEngine`, optimistic, More menu group "New threads in this topic"); `changeEngine` is optimistic too. Fake server: `POST /api/topics` honours `engine`, `/dev/delay` also delays creation; spec `e2e/new-entries.spec.ts`.
- Task list (`TaskSection` in `TaskList.tsx`, `logic/tasks.ts` `topicTasks`): a task is an agent
  item (`owner: agent`), so the open list comes from `store.items`: the open tasks of the topic, those of
  this conversation first, then "Other conversations (N)" folded. Each is an `ItemRow` (same actions,
  wait tag and age as any item) with its state mark and 5 diagonal progress bars (`TaskMarks.tsx`,
  tooltip "3/5 - <note>"). "Done (n)" lists the finished lines of this thread, from
  `GET /api/threads/{id}/tasks` and the `tasks` stream message (`store.tasks`). "Road map" opens the view,
  "Review" sends `REVIEW_PROMPT`. Never in the conversation, never folded (an old `tasksOpen` in the saved
  prefs is ignored). The header chip `#tasksChip` ("tasks N", N open tasks of the topic, phone) and
  Alt+T call `showTasks`: the column shows Tasks & background (on the phone, the full-screen column
  opens). `/tasks` does the same (WP16). Fake server: the scripted turn and `/dev/tasks` set the lines
  and keep their items in step.
- Permission prompts (WP15): an item with `tool {name, input}` for Edit, MultiEdit or Write draws
  `DiffView` (`logic/diff.ts` line diff, tokens `--diff-add`, `--diff-del`) instead of the command line.
  Every permission has a Comment field (`takesComment`) that rides as `note` with Allow, Allow always or
  Deny. The Allow always row text is the item's own choice label (the backend names the rule). On a
  single-select AskUserQuestion tab a "Chat about this" row (outside the numbered options) answers the
  parent item with `{note: CHAT_TEXT}` (no `answers`, so the backend denies the form with the text) and
  focuses the box. `/permissions` without argument opens `PermPanel` (mode radio, saved rules from
  `GET /api/topics/{id}/permissions` with Remove = `DELETE .../{rule_id}`); `/permissions plan` still sets
  the mode directly. Fake server: `/dev/item` adds a pending item, `/dev/state` returns `answers`.
- Forms (docs `docs/use-cases/forms.md`, look in `DESIGN.md`): the card (a form shows only in its own thread; the other threads of the topic show `FormElsewhere` ("Question waiting in <thread>") above the card) (`Prompt`, `PromptOptions`, `PromptField`, `PromptTabs`) draws options of at least 44 px with a number badge, click and tap first; a question always shows its free text field under the options (the Other row is not drawn; the field takes the cursor and the digit after the last option); the tabs say "question n of m", so there is no such label. A permission shows `ItemView.plain` above the smaller raw command; an `ExitPlanMode` item shows `ItemView.plan` (or `tool.input.plan`) as markdown in `PlanPage` with the choices the server offers (`accept_edits`, `manual`, `keep_planning`) and a feedback field. `promptKey` (`keyboard.ts`) follows every row of `crates/nier/tests/fixtures/forms/keys.json`: `logic/formKeys.table.test.ts` plays the table and `KNOWN_GAPS` stays empty (Escape cancels the form, also from the free text field; review rows 1 Submit answers and 2 Cancel; permission 4 refuses and Tab opens the comment field). Messages show no delivery ticks: only queued, sending and the red "not delivered" stamp with Resend and Edit.
- Wide conversation (`ChatEdges`, docs `docs/use-cases/wide-chat.md`): every element of the conversation column uses `max-width: var(--chat-w)` (token, 760px). The pref `wideChat` (`logic/prefs.ts`, saved in `nier-prefs`) sets `data-wide-chat` on the root, which makes `--chat-w` 100% on desktops; the two `.chatedge` buttons on the sides of `.convo` (chevron on hover, hidden on the phone and in the agent view) call `toggleWideChat`. Spec `e2e/wide-chat.spec.ts` (UC-wide-chat-1).
- Road map (`view: "roadmap"`, `components/Roadmap.tsx`, `store/slices/roadmap.ts`, docs
  `docs/use-cases/roadmap.md`): `GET /api/roadmap` (all chapters; the current topic is asked for by
  id when the list leaves it out), refetched 300 ms after item and topic stream messages while the view
  is open, the last map stays while it loads. Opened by `#roadmapBtn` and `/roadmap`. The layout is
  the pure `logic/roadmap.ts` `layoutRoad`: column is the longest path, the main chain stays on one
  row, lines turn only in the gaps between nodes, separate chains stack, unlinked nodes wrap; left to
  right on the desktop, top to bottom under 768 px. A node's "Open conversation" goes to its
  `event_id` (`openAt` loads older pages until it is there). Fake server: `dev/fake-roadmap.ts`,
  `POST /dev/roadmap {chapters}`; spec `e2e/roadmap.spec.ts`.
- Left column (`AgentColumn`): always shown on the desktop, nothing opens or closes it. It shows one
  view at a time: "Tasks & background" (default) or "Files" (`FilesPanel`). The header chips
  `#agChip` ("background N") and `#filesChip` ("files"), the tabs at its top, Alt+T, `/tasks`, Left in
  an empty box and a file link in a message call `showSide(tab)`, which switches the view in place.
  The view is kept per thread (`state.sideViews`, `logic/sideView.ts`, saved in `nier-side-view`, only
  the non-default ones). On the phone the column stays a full screen opened by those chips
  (`agPhone`) and closed by its Collapse button. The docs chip opens the Reader view, not the column.
- Background list and /btw (WP16): the left column's "Tasks & background" view shows the task list, then Background: running shells first, then running
  sub-agents, then "Finished (n)" folded (`backgroundOrder`). Sub-agents with `kind: "shell"` draw as
  non-clickable rows (command, running or done, elapsed). No line above the box repeats them. `/btw <question>` calls `POST /api/threads/{id}/btw` and shows
  `SideAnswer` (spinner, answer or error; Esc, Space or Enter close, c copies); nothing enters the
  conversation. Fake server: `/dev/shell`, `/dev/btw {ms}`.
- Sub-agent tokens: the number on a row and in the open view is `tokens`, the context size at the agent's last request; its `title` (`agentTokensTitle`) lists context, output, cache read, cache write and new input totals.
- Model, effort, context (WP10): `MetaChip` in the composer meta line shows `opus medium 34%` from
  `store.meta` (`GET /api/workers` `meta` and the `worker_meta` stream message; before the first status
  it falls back to the thread's `model_effective` and `effort_effective`); the percentage turns `--attn` at
  80 or more (`logic/meta.ts`). Click, Alt+P, `/model`, `/effort` or `/context` without argument opens
  `MetaMenu` (model radio and effort from the thread's engine in `store.engines`, `GET /api/engines`: `models` split into `main` and `older`, `efforts`, `default_model`; a `models_error` shows "Model list unavailable" with the message as tooltip; context bar, cache warm or cold, Compact and Clear); a choice
  calls `POST /api/threads/{id}/model` and the reply's `applies` shows "applies after this turn". `/model
  opus` and `/effort high` set it directly. Phone: the menu is a bottom sheet. Fake server: `/dev/meta`
  sets a thread's meta. The chip is hidden while a question blocks the box (the meta line is).
- Esc: `logic/keys.ts` `escAction` is the pure matrix (menu, modal, agent view, prompt, working, shell,
  Esc Esc clear or rewind, blur); `keyboard.ts` only executes the answer.
- Rewind (Esc Esc on an empty box, `/rewind`): pick a message, `POST /api/threads/{id}/rewind` with
  `dry_run` true shows how many later messages leave, Restore repeats it with `dry_run` false, reloads
  the thread and puts the text in the box.
- Sending never waits: `sendComposer` is synchronous, it adds a local event (negative id, delivery
  `sending`), the box clears, and the POST runs in the background. The reply of the POST or a streamed
  `event` swaps the local id for the real one (`replaceLocal`, `matchLocalSend`); a streamed `delivery`
  message sets `delivered` or `failed` with a reason. A failed bubble says "not sent: <reason>" with
  Retry (retry route, or a new POST for a local failure) and Edit (text back in the box, message
  withdrawn). "sending" shows only after 1 s. Hooks for tests: `/dev/delay`, `/dev/fail-delivery`.
- Queue (WP9): the server decides whether a message sent during a turn is held. `POST
  /api/threads/{id}/messages` answers `{event_id}` (delivered or queued as before) or `{held_id}` (held in
  Nier): the local bubble then turns into a gray, dashed held bubble under the spinner (`HeldList`,
  `store.held`, filled by `GET /api/threads/{id}/held` on thread open and the `held {thread_id, items}`
  stream message; `store.hold` comes from `hold` in `GET /api/workers` and turns true when a held answer
  arrives). Up in an empty box at caret 0 takes the last held message back (`logic/queue.ts`
  `takeBackTarget`, removed at once, `DELETE /api/threads/{id}/held/{held_id}`; 409 toasts "Already sent"
  and keeps the text as a copy). Ctrl+Enter with text sends with `now: true` (never held); in an empty box
  with held messages it calls `POST /api/threads/{id}/held/send`. With no held message, Up is the history.
  Fake server: `/dev/hold` turns holding on, `/dev/steal-held` empties the list without telling the
  client; held messages flush as one message when the scripted turn ends.
- Proposals that apply (WP11): opening a `proposal` card (rail, later list) fetches `GET
  /api/items/{id}/preview` and shows "Accept will: <summary>" (`ProposalPreview`, `store.previews`).
  Accept calls the normal answer route; the server applies it and returns the closed item with `result
  {summary, name, topic_id, thread_id, created}`, which the client shows as a toast ("Created <name>",
  "Sent to <name>" for route items) with an Open button (`resultToast`). Toasts take an optional action
  (`ToastAction`) and are drawn bottom center on desktop, top on the phone.
- Move a thread: ChatHead More menu "Move to topic" sets `store.pickTarget`, the Switcher then lists the
  other topics only (no pin, no Sort) and a pick calls `POST /api/threads/{id}/move {topic_id, dry_run:
  true}`; `MoveSheet` shows the summary and plan, Apply repeats it with `dry_run` false, reloads the topics
  and toasts "Moved to <topic>" with Undo, which opens Sort on the Applied tab (`store.sortTab`).
- Kind proposals: a `propose-kind` card (`logic/topics.ts` `kindTarget`, from the item `name` and the
  body's `data.kind`) shows the tag `<topic> → <kind>` next to its text, since the target may be
  another topic than the card's.
- Rename a thread: ChatHead More menu "Rename thread" (not for Chat) opens `RenameThread`
  (`SmallModals.tsx`, modal `rename`) with the current title; Enter or Rename calls `POST
  /api/threads/{id}/rename {title, dry_run: false}`, reloads and toasts "Thread renamed to <title>" with
  Undo (Sort, Applied); an error stays in the sheet. Topics have no rename screen: their names change
  through Sort proposals.
- Thread list: `adaptTopic` orders a topic's threads by `last_activity` (`logic/threads.ts`
  `byActivity`), `applyEvent` moves a thread up live on a visible message (`touchThread`), so every
  view lists threads in the same order. The ChatHead picker (`ThreadPicker`) scrolls past 70% of the
  screen, ends with "Archived threads (N)", and More has "Archive thread" / "Unarchive thread"
  (`toggleThreadArchive`, `POST /api/threads/{id}/archive|unarchive {dry_run: false}`).
- Split: ChatHead More "Split topic..." (not for Chat) and the message menu "Split from here..." (`MsgMenu` `split`, the event id of a user block or of an agent block's first event, `eventIdOfKey`) call `startSplit`, which opens `SplitSheet` (name, goal, the range checkbox "From <first line> to the end of <thread>", the other threads as checkboxes; `logic/split.ts` builds one part). Preview runs `POST /api/topics/{id}/split` with `dry_run` true and shows summary and plan; Split repeats it, reloads, opens the new topic's thread and toasts "Split into <name>" with Undo (Sort, Applied). Fake server: a one-part split of whole threads.
- Chat (WP12): `kind: "chat"` is a normal topic the backend makes when `nier serve` starts (`GET /api/chat` returns
  `{topic_id, thread_id}`, or 404 while it does not exist yet: no toast, `chatThread` just returns, and
  once the topics are loaded without Chat the Chat button is disabled with the title "Chat is not available
  yet: Nier creates it when it starts", `logic/topics.ts` `chatMissing`); the client keeps it in `store.topics` so the thread opens like any other, but
  `listedTopics` hides it from the Switcher, `SlotBar` counts and the start pick. The Chat button left of
  the slots, `c` outside inputs and Alt+C anywhere call `toggleChat` (open Chat and focus the box; again
  to return to the thread you came from). A `route` item of the chat topic is drawn as a card in the
  thread (`RouteCards`: the first non-dismiss choice is the primary button, `dismiss` is "Not now"), not in
  the later list; picking it answers the item and the closed item's `result` gives the "Sent to <name>"
  toast with Open. A card with `similar` says "Similar: <topic>, send there?" with a Send to <topic> link (`sendRoute` with `topic_id`); Edit swaps the body for a textarea and Send sends `text`; Send elsewhere sets `pickTarget {route, text}` and the Switcher's pick answers with `topic_id`. A `propose-topic` with `similar` shows "Use <topic> instead" in its preview, which refuses it with `useInsteadNote` (`logic/route.ts`). Done, Topic info, Move, Pause and Archive are hidden for Chat. Fake server: the seed has
  Chat (topic 15, thread 17), `GET /api/chat` is 404 without it, `/dev/route {topic, text}` makes a route item.
- La Poste (`docs/use-cases/laposte.md`): an item with `laposte` set (a `later` item with `laposte_mid` on the server) is drawn as a card in its topic's thread by `LaposteCards` (`logic/laposte.ts`), never in the later list, and its rail row has no actions. A Chat card (`stage: "triage"`) shows Haiku's suggestion when the server has one (`laposte.advice`, "Suggestion: <topic> › <thread> — <reason>" or "new topic <name>", `adviceLine`) with Send there (`answer.there`: `send` with `topic_id` and `thread_id`, or `new` with the name; Enter on the focused card does the same; opening the card from Chat needs you focuses it), else Send to <suggested> (`similar`), Other topic… (`pickTarget {laposte}` through the Switcher, "Send this La Poste message to which topic?"), New topic (name prefilled from the text), Refuse… (a one-line reason the sender sees, Enter sends it, empty = "refused"; `answer.refuse`), Later (1 h, 4 h or tomorrow 9:00; `answer.later(until, label)`) and Reply… (stays open, "You replied: ..."); a topic card (`stage: "topic"`, `lane: "soon"`) offers Send to the agent, Reply… and Dismiss. Every choice is `POST /api/items/{id}/answer` (`answer.*` in `logic/laposte.ts`), Dismiss is the dismiss route; errors toast "Not done: ...". `GET /api/laposte` is read at start and every minute (`store.laposte`): Chat shows `statusLine` for `popup`, `down` and `incompatible`; the More menu of a topic has "Send La Poste message" (`LaposteSend`: To with the address book of `/api/laposte/people` plus `moi`, Type, Message) unless the state is `off`. The server sends the desktop notification, not the client. Fake server: `/dev/laposte {state, detail}` sets the status (reset to `off`), `/dev/laposte-card {from, body, suggested?, advice?: {topic?, thread?, new_topic?, reason}, attachment?, stage?, topic?}` makes a card, `/dev/laposte-log` returns what was sent and replied; e2e `e2e/laposte.spec.ts`.
- Stream refresh: stream messages that arrive while `refresh()` is fetching are buffered and replayed after
  its snapshot is applied, so a snapshot older than a message never wins.
- Topic list: the `topics` stream message (any applied topic change or undo on the server, agent routes
  included) reloads `GET /api/topics` (`loadTopics`). Fake server: `/dev/topic {id, state?, name?}`
  changes a topic as an agent route would and emits `topics`; e2e `e2e/todo.spec.ts`.
- Composer keys (`logic/keys.ts` pure rules, `components/composer/useComposerKeys.ts` holds the pure `composerKey(e, ctx)` table and runs it; `useDraft`, `useAutocomplete`, `useAttachments` and `PastedChips` own the rest of the box): Ctrl+C clears text (kept in the
  per-thread cleared ring of `logic/drafts.ts`, 20, joined to the Up recall list with the last sent text),
  empty and working interrupts, a selection copies; Ctrl+S stashes the text (back after the next send or
  on Ctrl+S in an empty box); Ctrl+R prompt history modal; Ctrl+F `FindBar` (matches drawn with the CSS
  Custom Highlight API, a `find-cur` outline on the message where it is missing); Alt+Up/Down jump between
  your messages outside the box; `?` in an empty box opens Help; `/` after a space opens the commands menu
  mid-prompt; Ctrl+] then a character moves the caret on pi topics; "ultrathink" shows a tag.
- `src/logic/`: pure, unit-tested rules (keys, slot assignment, prompt form, batching outbox,
  event grouping, the walk through what waits, thread state derivation, topic list, files, history paging, markdown
  notes, sort proposals and undo, backend address).
- `src/store/`: one store (`store.ts`: `State` is the intersection of the slice states, `set`, `getState`,
  `useStore`), `runtime.ts` (`rt`: the module-level singletons: timers, the open stream, local ids, the
  creation promises), `slices/<name>.ts` (one slice each: its state fields, `<name>Initial()` and its
  actions) and `actions.ts`, a barrel of `export *` over the slices that components import. Slices
  import only slices below them in `store/arch.test.ts` (nav, settings, stats, side, perms, slots, items,
  stream, picks, send, prompt, topics, laposte, triage): a new import upward or a cycle fails the test,
  as does a change of the `State` keys.
- `src/components/`: one component per element, screens compose them; `src/keyboard.ts` is the
  single global key handler.
- `dev/fake-server.ts`: serves the same API with scripted data, a simulated working agent with
  sub-agents, and `/dev/*` hooks for tests.
- Reader (`components/Reader.tsx`, `store/reader.ts`, `logic/reader.ts`, `state.reader`, `view: "reader"`): the Nier logo toggles it, the docs chip of a topic with a `doc_page` opens `<repo>/<path>` through `parseDocPage` when the reader has that repo (else a toast), and the existing Files chip stays the way into the Files tab. The repos (`{name, available, kind}`) come once from `GET /api/reader/repos` into `reader.repos` (`loadRepos`); the first one opens by default, and the tabs show only with two or more. A `briques` repo (default `replicant`, the briques the concierge installed) shows the line "Briques installed on this machine by the concierge" over its category sections; each brique row has its label, its description on one line (full text in the tooltip), and small tags for the audience (`shortTag`: the part before ` ; `, 40 characters at most, full text in the tooltip) and the tools; its pages (What it does, Rules given to agents, Skill: x, Agent: x) list under it when it or one of them is open, their description in the tooltip. A missing folder shows "The folder of <repo> is missing on this machine". The list comes from `GET /api/reader/{repo}/index`, search from `/search` (200 ms debounce, answers of an older query dropped), pages from `/page`; `FrontHeader` shows the front matter name as a tag and the description, plus the page title when the text has no `# ` heading (`hasHeading`). `resolveLink` (unit tested) turns a relative markdown link into a repo path (drops `#` and `?`, refuses absolute paths, other schemes, `..` past the root, hidden parts and non-`.md`); `Md` gets a `link` callback and draws a clickable link only for a page, other links keep the old rules. Refresh calls `POST /api/reader/{repo}/refresh` and always reloads; `refreshNote` says "Reloaded" for briques (no git there) and the git outcome for docs. The page button calls `openChatWith(askDraft(...))`: "Ask to change this" appends `Please change \`<repo>/<path>\`: ` for a docs repo; on a brique it reads "Propose a change" and appends `Propose a change to the brique <id> (<path in the brique>) through the conciergerie: `, since briques are overwritten when the concierge updates them; nothing is sent. On the phone the list and the page are two panes (`reader.pane`). The fake server (`dev/fake-server.ts`) serves a `replicant` briques repo and an `infra` docs repo for `e2e/reader.spec.ts`.

## Conventions

- Colors, sizes, fonts only through tokens (`src/tokens.css`); both themes pass the mockup's
  contrast choices. Source Sans 3 is bundled (`@fontsource`), nothing loads from the network.
- Thread state (needs you, working, your turn, idle) is derived on the client from open blocking
  items, the worker state of the stream and the turn flag of `GET /api/workers`.
- Live activity (verb, elapsed, tools) is derived from the thread's events and its worker state;
  tokens are not available from the API yet.
- A selected answer is never sent at once: blocking answers go with "Send answers"; others are
  selected on the server (outbox) and go with the next message or "Send now".
- Every route type of the topics work lives in `src/api/types.ts` (files, history, applied,
  agent writes, session group proposals); `api.yaml` lacks the history routes
  (`/api/threads/{id}/history`, `/api/transcripts/{id}/events`), their types follow the Rust
  handlers.
- Undo is always two steps: a dry run shows the changes, a second click applies them.
- No topic is private; the client has no private UI.
- Wire shapes of `api.yaml` win over the plan; anything the client needs that `api.yaml` lacks is
  declared only in `src/api/types.ts` extension kinds.
- Disk line (2026-12): `store.disk` comes from the `hello` message and the `disk` message (`{full, low, free_bytes, path}`); `App.tsx` renders `#diskBanner` (`logic/disk.ts` `diskLine`, `diskTitle`, colour `--attn`) next to the update banner. `health()` returns the body of a 503 so Settings (`serverLine`) says "not healthy, disk full (…)" and keeps "not reachable" for no answer. Fake server: `POST /dev/disk {full, low, free_bytes, path}` emits `disk` and makes sends and retries answer 507; spec `e2e/disk.spec.ts` (UC-send-7).

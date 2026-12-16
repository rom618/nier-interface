# Forms recorded from Claude Code

As rom, I want every permission and question form Nier shows to be checked against what Claude
Code really sends and really accepts, so that a Claude Code update that changes a form is caught by
a test and not by a stuck conversation.

Fixtures live in `crates/nier/tests/fixtures/forms/`: one `<name>.json` per form kind and
`keys.json`, the key table. Every fixture is stamped with `claude --version`.

- UC-forms-1 (live, recorded) `npm run forms:record` in `client/` records one form of each kind on
  the test instance with the permission judge `nier` and Haiku: permissions Bash, Edit, Write,
  WebFetch and MCP; questions with one choice, multiSelect, several tabs, an Other answer, and a
  button question without options; plan approval (ExitPlanMode in plan mode). Each fixture holds the
  hook payload as the test database stored it, the answer sent to `POST /api/items/{id}/answer`, the
  decision Claude Code accepted (checked through the tool result in the transcript) and the Claude
  Code version. Nothing private is kept: paths are placeholders.
- UC-forms-2 (live, recorded) With the judge off, the recorder opens each dialog in Claude Code's own
  terminal, sends keys with `tmux send-keys` and captures the pane after each key; the frames are
  stored with the fixture or with `keys.json`.
- UC-forms-3 (unit) `keys.json` lists, per context (`question.single`, `question.multi`,
  `question.other_field`, `question.review`, `permission`, `plan`) and key, the action Claude Code
  does (`move`, `pick:n`, `toggle`, `submit`, `next_tab`, `prev_tab`, `cancel`, `type_other`,
  `allow_always`), each backed by a recorded frame.
- UC-forms-4 (integration) `cargo test -p nier --test forms_recorded` sends each fixture's payload
  through `/internal/permission`, reads the item through the item routes, answers it with the recorded
  answer through `POST /api/items/{id}/answer`, and the decision the hook receives equals the recorded
  accepted decision.
- UC-forms-5 (unit) `formKeys.table.test.ts` drives `promptKey` over every row of `keys.json`; a row
  Nier does not follow yet is listed in `KNOWN_GAPS`, which only shrinks (a row that passes while
  listed fails the test).
- UC-forms-6 (e2e) `e2e/form-keys.spec.ts` plays a sample of the table in the browser at the desktop
  and the iPhone viewport.
- UC-forms-9 (e2e) A permission card shows the plain line (`ItemView.plain`) above the raw command,
  which is smaller and muted.
- UC-forms-10 (e2e) A plan approval shows `ItemView.plan` as a markdown page inside the card, with the
  choices the server offers and a feedback field; "Keep planning" sends the feedback as the note.
- UC-forms-7 (unit) `npm run forms:check` re-records and compares shapes (keys and types, not
  wording) against the committed fixtures and fails naming each changed form; the comparison itself
  is a pure function with tests.
- UC-forms-8 (unit) A daily user timer runs the check only when `claude --version` differs from the
  stamp of the fixtures, and opens an item through the agent route when it fails; the version test is
  a pure function with tests.

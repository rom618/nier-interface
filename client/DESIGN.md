# Design

Tokens live in `src/tokens.css` (light, dark via `prefers-color-scheme` or `data-theme`).

- Palette by role: `--bg`, `--surface`, `--surface-2`, `--text`, `--text-muted`, `--border`,
  `--accent` (ink), `--accent-text`, `--attn` (amber: needs you), `--ok`, `--warn`, `--danger`
  (red only for failures), model colors `--m-opus`, `--m-sonnet`, `--m-haiku`.
- Road map: `--lit`, `--lit-soft`, `--lit-text` (the path already taken), `--road-line` (lines and
  node borders, 3:1 on `--surface`), `--grid` (the dotted background), `--attn-text` (amber text on
  `--attn-soft`). `logic/roadmapColors.test.ts` checks their contrast in both themes.
- Type: `--font-body` (Source Sans 3), `--font-mono`, sizes `--text-xs`, `--text-s`, `--text-m`, `--text-l`.
- Space `--space-1` to `--space-6`, radius `--radius-s` and `--radius-m`, shadows `--shadow-2`,
  tap target `--tap` (44 px).

Components (`src/components/`): `Primitives` (Btn, LinkBtn, IconBtn, Chip, Chev, Ind, MenuWrap,
Modal), `Icon`, `Header`, `SlotBar`, `UsageMeter` (dot on the serving account, frame while its cache is warm, arrow on a different next account), `ChatScreen`, `ChatHead`, `Messages` (blocks and
live activity), `Composer` (slash, @ files, shell mode, recall), `Prompt` (the card for questions, permissions and plans: tabs, options of at least 44 px with a number badge, click and tap first, the free text field always visible under the options of a question, a key hint line on desktop; with `PromptOptions`, `PromptField`, `PromptTabs`),
`TaskMarks` (state mark and progress bars of a task), `RunAgain` (the small button that runs a failed script again, on its red row, the failed block in the conversation and the Closed list), `ItemRow` (rail and later rows; an agent to-do that waits carries a tag, `.tag act` once due), `Rail`, `LaterList`, `Roadmap` (chapter tabs, map, folded unordered tasks and detail bar, with `RoadmapParts`; every node is a button, colour is never the only sign of a state), `AgentColumn` (list and transcript view),
`Switcher` (counts, needs-you filter, engine step of a new topic), `EnginePick` (radio row of engine chips with the Auto tag, used by the switcher and the thread menu), `WalkBar` (the bar under the conversation head while going through what waits in other topics: position, Previous, Next, Back), `Help`, `SmallModals` (history, rewind), `TaskList` (the thread's task list with progress bars, top of the left column), `MetaChip` (muted `model effort %` in the composer meta line, percentage in `--attn` from 80) and `MetaMenu` (model radio, effort segment, context bar, Compact and Clear; bottom sheet on the phone),
`Stats` (with `AgentWrites`), `Sort` (proposals, applied), `Undo` (dry-run then confirm),
`FilesPanel` (side column tab), `TopicInfo`, `History` (earlier sessions), `Blocks` (message
blocks shared by the live thread and history), `Md` (markdown notes and previews; an optional `link` callback makes relative links clickable), `Reader` (the Nier reader: repo tabs, recent changes, page list with search, page view, Ask to change this; one pane at a time on the phone).

One layout switch at 768 px: header slots and usage bars on desktop, slot bar at the bottom and a
usage strip on top on the phone; the rail becomes a bottom sheet and sub-agents a full screen.

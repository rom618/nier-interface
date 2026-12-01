# Account per conversation

As rom, I want each conversation to show which aether account it is tied to right now, so that I
see where its usage lands without opening the stats.

- UC-accounts-1 (e2e) The thread header (and the thread menu, and the topic's row in the switcher)
  shows a small mark with the account's initials, in the color of the matching usage chip.
  Source: `GET /api/accounts/threads` answers `[{thread_id, account, last_at}]` for the latest worker
  session of each thread of a non-archived topic. Aether offers no route that names the account of
  a session's latest request, so `services/stats.rs` asks `/api/agent/usage/sessions?ids=...&from=`
  over the last 48 hours (it lists the accounts that served the session, sorted, and `lastAt`); when
  several served it, one more call with `from` just before `lastAt` narrows to the account of the
  latest request. Answers are cached 60 s per session in `AppState.accounts`; the client polls with
  the usage (every 60 s), so no aether call happens per render.
- UC-accounts-2 (e2e) A thread with no recent aether request (or aether unreachable) shows no mark.

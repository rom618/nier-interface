# Account per conversation

As rom, I want to see which aether account serves the conversation I have open, so that I know where its usage lands without opening the stats.

- UC-accounts-1 (e2e) In the header's usage meter, the account that served the open conversation's latest request shows a filled dot and a highlighted chip; the other accounts show an empty dot. Source: `GET /api/accounts/threads` answers `[{thread_id, account, last_at}]` for the latest worker session of each thread of a non-archived topic. `services/stats.rs` asks aether's `/api/agent/usage/sessions?ids=...&from=` over the last 48 hours and reads `currentAccount` (the account of the session's latest request, added to aether on 2026-12-01); an older aether without it falls back to `accounts` plus a narrow second call. Answers are cached 60 s per session in `AppState.accounts`; the client polls with the usage (every 60 s).
- UC-accounts-2 (e2e) A conversation with no recent aether request (or aether unreachable) lights no dot. The meter is hidden on the phone.

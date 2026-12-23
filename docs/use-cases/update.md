# Release update

A machine that does not build Nier itself downloads the build GitHub made on the last push to
`main` and switches to it from its own Settings. The machine opts in by setting `NIER_UPDATE_URL`;
a machine that builds from source never sets it and sees no update row.

## Stories

- As the user, I want an Update button in Settings, so that this machine gets the newest build
  without a shell and without a compiler.
- As the user, I want a failed update to put the old build back, so that a bad release never
  leaves Nier down.
- As the user, I want a download whose checksum differs to change nothing, so that a broken or
  tampered file is never run.

## Use cases

- UC-update-1 Apply: actor the user or `nier update apply`; the tarball is downloaded, its
  sha256 checked, unpacked to `releases/<build>`, `current` switched to it, `nier-client`
  installed, the service restarted, `/api/health` reports `ok` and the new build; the three newest
  releases stay, older ones are deleted; the state file ends `done`.
- UC-update-2 Bad checksum: the download does not match `latest.json`; nothing is unpacked,
  `current` is untouched, the service is not restarted, the state file ends `failed` with the reason.
- UC-update-9 Stale tarball: right after a release the tarball may still be the previous build; on a
  sha256 mismatch the update waits 20 s, re-reads `latest.json` and downloads again, up to 3 more times,
  then fails as in UC-update-2; a tarball that does not match is never unpacked.
- UC-update-3 Health never reaches the new build within the wait (60 s), or the new build answers
  but stays unhealthy for the wait, and no migration had started: the service is stopped, the
  database is read, and when it holds only versions the old build knows `current` is switched back,
  the service is started again, the state file ends `rolled_back`, exit code 1.
- UC-update-10 Database update in progress: while the new build answers `phase: migrating` (copy of
  the database, migrations, startup tasks), the update waits with no fixed deadline as long as the
  progress mark (step, bytes copied, bytes read and written by the process) keeps changing; the
  state file stays `running` with step `health:<step>`, refreshed once a minute; it ends `done`
  once the build reports `ok`.
- UC-update-11 Stalled database update: the progress mark is frozen for 10 minutes, the service
  restarts, or it stops answering after the migrations started: nothing is rolled back (the old build
  may no longer start on the migrated database), the new build is left in place, the state file ends
  `failed` with step `kept`, exit code 1. A stall or restart during the open or the copy of the
  database, before any migration, rolls back as in UC-update-3.
- UC-update-12 Rollback refused: before switching back the service is stopped and the database is
  read; when it already holds a version the old build does not know, or cannot be read, `current` stays
  on the new build, the service is started again, the state file ends `failed` with step `kept`.
- UC-update-7 Drain: before restarting (and before a rollback restart), the update polls `/api/health`
  until `delivering` is 0 so no message is lost in flight; it waits at most 120 s, then restarts anyway
  (a message still queued then becomes "Not sent" at startup).
- UC-update-8 Reload: `nier update apply` runs `systemctl --user daemon-reload` before each restart
  (and before a rollback restart), so changed unit files are picked up.
- UC-update-4 Same build: `latest.json` names the running build; nothing is downloaded or changed.
- UC-update-5 Not enabled: `NIER_UPDATE_URL` is unset; `GET /api/update` says `enabled: false`,
  `POST /api/update` answers 404, Settings shows no update row.
- UC-update-6 Button: Settings shows the version, and an "Update to <build>" button when a newer
  build exists; a click posts, the button reads "Updating..." while the state is `running`; a
  `failed` or `rolled_back` state shows its error line.

# Scripts I run from Nier

As rom, I want a script an agent asks me to run to end properly and to be runnable again when it
failed, so that nothing is left half done or stuck.

- UC-script-1 (e2e waiting.spec) Actor: rom. Trigger: a script ran and failed.
  1. "Run again" sits on its red row, on the failed result in the conversation and in the Closed
     list. It runs the same script, asking the password first when it needs root.
  2. The item shows its live log as on a first run; the agent gets the new result, marked "run
     again". A script can be run again as often as it fails.
  - Failures: the file is gone ("ask the agent for a new one", the item stays closed); it ended
    well, is running or was dismissed (refused).
- UC-script-2 (integration) Actor: rom. Trigger: the password window of a root script is closed
  without a password.
  1. Nothing ran and the agent is told nothing. The item stays as before with "The password window
     was closed, so nothing ran." and Run still there; a run again goes back to its earlier failure.
- UC-script-3 (e2e waiting.spec) Actor: rom. Trigger: a script ran and failed, in a topic that is
  not on screen.
  1. Its row under Other topics keeps the script's name and what it does, says "failed (exit n)"
     and shows the last log lines wrapped, with Run again, Open conversation and Remove.
  2. Remove only takes the row off the screen; the item stays in the Closed list.
- UC-script-5 (e2e waiting.spec) Actor: rom. Trigger: a script failed, and a later script of the
  same conversation then runs fine.
  1. The red row of the failed one goes by itself, wherever the later one was run from. The
     conversation and the Closed list keep the failure, with Run again.
- UC-script-4 (integration) Actor: Nier. Trigger: Nier restarts while a script runs. The script
  goes on and its output keeps reaching the log beside it.
  1. When Nier is back it follows the script as before and settles the item with its exit code,
     also when the script ended while Nier was down.
  - Failure: the script is gone and left no exit code: the item is failed with "Nier restarted
    while it ran, so how it ended is unknown; read its log before running it again", and the
    agent is told like for any failure.

## On Windows

- UC-script-6 (integration) Actor: rom. Trigger: Run on a `.ps1`, `.cmd`, `.bat`, `.sh` or `.exe`
  script. It runs with its output in the live log; `.ps1` runs in Windows PowerShell, `.sh` in Git's
  bash.
  - Failures: a `.sh` script without Git for Windows, or another kind of file: the run fails and the
    log says why.
- UC-script-7 Actor: rom. Trigger: Run on a script that needs administrator rights.
  1. The Windows administrator window appears instead of the password window. Accepted, the script
     runs as administrator and writes into the same log.
  - Refused: nothing ran; the item says so and keeps Run. Not yet tried with the real window.


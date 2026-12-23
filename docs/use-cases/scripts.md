# Scripts I run from Nier

As rom, I want a script an agent asks me to run to end properly and to be runnable again when it
failed, so that nothing is left half done or stuck.

- UC-script-4 (integration) Actor: Nier. Trigger: Nier restarts while a script runs. The script
  goes on and its output keeps reaching the log beside it.
  1. When Nier is back it follows the script as before and settles the item with its exit code,
     also when the script ended while Nier was down.
  - Failure: the script is gone and left no exit code: the item is failed with "Nier restarted
    while it ran, so how it ended is unknown; read its log before running it again", and the
    agent is told like for any failure.

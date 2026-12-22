# Install from a release

A machine that does not build Nier itself runs `install.sh`: it downloads the release, links the
systemd units, writes `nier.env`, trusts the Nier folders in Claude Code, and optionally adds the
desktop launcher and the MCP server. Running it again changes nothing that is already right. After
the first install, versions change through `nier update apply` or the Update button.

## Stories

- As the user, I want one command to set up a new machine, so that I do not follow a README by hand.
- As the user, I want a second run to change nothing when everything is already right, so that I can
  run it any time to check or repair.
- As the user, I want `--dry-run` to show what would change, so that I can look before it touches the
  system.
- As the user, I want my own files saved before they are replaced, so that nothing I wrote is lost.
- As an agent, I want every question answerable by a flag or a variable, so that it runs without a
  terminal.

## Use cases

- UC-install-1 New machine: with `claude`, `~/.claude.json`, tmux and curl present, the release is
  downloaded (or `--tarball`), its sha256 checked, unpacked to `releases/<build>` and `current`
  switched to it; `~/.local/bin/nier` and `nier-client` link to it; `nier.env` is written in 0600
  with the profile keys and `NIER_UPDATE_URL`; the five units are links to `current/deploy`, then
  `daemon-reload` and `enable --now` for `nier-tmux`, `nier` and `nier-health.timer`; the two Nier
  folders are trusted; the launcher, the icons and the MCP server are added; `/api/health` answers.
- UC-install-2 Second run: nothing is written and no `systemctl` call changes anything; the
  profile, the update channel, the keys, the launcher and the MCP server are read from the machine,
  so no question is asked.
- UC-install-3 Dry run: the checks and the download run, every change is printed as `would: ...`,
  the file tree is identical afterwards, and the last line is `dry run, nothing changed`. Without
  `--yes` and without a terminal the script stops and says to use `bash <(curl ...)` or `--yes`.
- UC-install-4 Units: a unit that is a copy identical to the release becomes a link with no backup;
  a broken link or a link into an old release is replaced; a different copy is saved under
  `~/.local/state/nier/install-backup/<time>/` and replaced, with a note about drop-ins; one
  `daemon-reload` follows; units that are not Nier's are never touched.
- UC-install-5 `nier.env`: only the keys that are missing are added, in the order of the profile
  template; a key already there changes only when its variable is given (`note: changed KEY`);
  other lines, comments and order stay; the previous file is saved first; values are never printed.
- UC-install-18 No usage service: with no aether (or ccflare) address, `NIER_USAGE` is written empty,
  so Nier starts on the account `claude` is signed in to, without a usage meter, and a note says so.
  A `nier.env` that names the service without its address, which stops Nier at start, is repaired by
  running the installer again; giving the address later turns the meter on.
- UC-install-6 Vital prerequisite missing: no `claude` in the unit's `PATH` (or only outside it),
  no `~/.claude.json`, glibc older than 2.39, no user systemd session: the script stops before
  writing anything and prints the fix.
- UC-install-7 Source build: when `~/.local/bin/nier` is not the release link, nothing changes unless
  `--switch-from-source` is given (or the question is answered yes).
- UC-install-8 Wrong sha256: nothing is unpacked or written, the temporary folder is removed, the
  exit code is 1.
- UC-install-9 A trusted parent folder is enough: when a parent of each Nier folder is already
  trusted, `nier migrate trust` is not run. Claude Code running: `nier migrate trust` refuses; the rest is installed, a note gives
  the command to run once Claude Code is closed, and the next run adds the trust.

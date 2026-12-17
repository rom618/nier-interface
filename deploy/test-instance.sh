#!/bin/bash
set -euo pipefail
T="${NIER_TEST_DIR:-$HOME/.cache/nier-test}"
BIN="${NIER_BIN:-$(cd "$(dirname "$0")/.." && pwd)/target/release/nier}"
mkdir -p "$T/data" "$T/topics" "$T/scratch" "$T/state" "$T/tmux" "$T/warm" "$T/docs" "$T/legacy-none"
chmod 700 "$T/tmux"
ENV=(
  NIER_HTTP=127.0.0.1:${NIER_TEST_PORT:-7349}
  NIER_DB="$T/data/nier.db"
  NIER_SOCKET="$T/state/nier.sock"
  NIER_TOPICS="$T/topics"
  NIER_SCRATCH="$T/scratch"
  NIER_REPOS="$T/repos"
  NIER_LEGACY_ISSUES="$T/legacy-none"
  NIER_CLIENT_TOKEN="$T/state/test-token"
  NIER_CIEL_DSN="$T/state/no-dsn"
  NIER_WARM_DIR="$T/warm"
  NIER_DOCS_REPOS="$T/docs"
  NIER_MODEL=haiku
  NIER_HOLD_ENGINES="${NIER_HOLD_ENGINES-}"
  NIER_IDLE_SWAP_SECS="${NIER_IDLE_SWAP_SECS-}"
  NIER_PERMISSION_JUDGE="${NIER_PERMISSION_JUDGE-}"
  NIER_SORT_MODEL=haiku
  NIER_AETHER_KEY="$HOME/.config/aether/key"
  NIER_USAGE="${NIER_USAGE-}"
  NIER_AETHER_URL="${NIER_AETHER_URL-}"
  NIER_PI_BIN="$HOME/.pi/agent/bin/pi"
  NIER_AGY_BIN="${NIER_AGY_BIN:-agy}"
  NIER_AGY_GUARD="${NIER_AGY_GUARD-}"
  NIER_AGY_CONTEXT_COMMAND="${NIER_AGY_CONTEXT_COMMAND-}"
  TMUX_TMPDIR="$T/tmux"
  PATH="$HOME/.local/bin:$HOME/.pi/agent/bin:/usr/local/bin:/usr/bin"
)
case "${1:-start}" in
  trust)
    env "${ENV[@]}" "$BIN" migrate trust
    ;;
  key)
    env "${ENV[@]}" "$BIN" agent-key create test --scope write --file "$T/state/agent-key" --force
    ;;
  start)
    args=()
    for e in "${ENV[@]}"; do args+=(--setenv="$e"); done
    systemd-run --user --unit "${NIER_TEST_UNIT:-nier-test}" -p KillMode=process "${args[@]}" "$BIN" serve
    ;;
  stop)
    systemctl --user stop "${NIER_TEST_UNIT:-nier-test}" || true
    systemctl --user reset-failed "${NIER_TEST_UNIT:-nier-test}" 2>/dev/null || true
    for _ in $(seq 50); do
      [ "$(systemctl --user show -p LoadState --value "${NIER_TEST_UNIT:-nier-test}")" = "not-found" ] && break
      sleep 0.2
    done
    TMUX_TMPDIR="$T/tmux" tmux -L nier kill-server 2>/dev/null || true
    ;;
esac

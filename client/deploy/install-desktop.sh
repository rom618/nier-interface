#!/usr/bin/env bash
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
client="$(dirname "$here")"
profile="${1:-debug}"
bin="$client/src-tauri/target/$profile/nier-client"
icons="$client/src-tauri/icons"

if [ ! -x "$bin" ]; then
  echo "missing binary: $bin (build it first)" >&2
  exit 1
fi

mkdir -p "$HOME/.local/bin" "$HOME/.local/share/applications"
ln -sfn "$bin" "$HOME/.local/bin/nier-client"
echo "linked $HOME/.local/bin/nier-client -> $bin"

for size in 32 64 128 256 512; do
  dest="$HOME/.local/share/icons/hicolor/${size}x${size}/apps"
  mkdir -p "$dest"
  case "$size" in
    32) src="$icons/32x32.png" ;;
    64) src="$icons/64x64.png" ;;
    128) src="$icons/128x128.png" ;;
    256) src="$icons/128x128@2x.png" ;;
    512) src="$icons/icon.png" ;;
  esac
  rm -f "$dest/nier.png"
  install -m644 "$src" "$dest/nier.png"
  echo "copied $dest/nier.png"
done

entry="$HOME/.local/share/applications/nier-client.desktop"
rm -f "$entry" "$HOME/.local/share/applications/nier.desktop"
while IFS= read -r line; do
  case "$line" in
    Exec=*) printf 'Exec=%s\n' "$HOME/.local/bin/nier-client" ;;
    *) printf '%s\n' "$line" ;;
  esac
done < "$here/nier.desktop" > "$entry"
echo "wrote $entry"

command -v update-desktop-database >/dev/null && update-desktop-database "$HOME/.local/share/applications" || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t "$HOME/.local/share/icons/hicolor" || true
echo "done"

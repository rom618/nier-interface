#!/usr/bin/env bash
set -euo pipefail

REPO=rom618/nier-interface
ARCHIVE=nier-linux-x86_64.tar.gz
DIR=${NIER_UPDATE_DIR:-$HOME/.local/lib/nier}
BIN=$HOME/.local/bin
UNIT_DIR=$HOME/.config/systemd/user
ENV_FILE=$HOME/.config/nier/nier.env
BACKUP=$HOME/.local/state/nier/install-backup/$(date +%Y%m%d-%H%M%S)
UNIT_PATH=$HOME/.local/bin:$HOME/.pi/agent/bin:/usr/local/bin:/usr/bin
LAUNCHER=$HOME/.local/share/applications/nier-client.desktop
ICONS=$HOME/.local/share/icons/hicolor
DESKTOP_MARKER=X-Nier-Installer=1
UNITS=(nier.service nier-tmux.service nier-health.service nier-health.timer nier-update.service)
ENABLE=(nier-tmux.service nier.service nier-health.timer)

CMD=install YES=0 DRY=0 PROFILE="" CHANNEL="" TARBALL="" DESKTOP="" MCP="" SWITCH=0
NOTES=()
TMP=""
SRC_PKG=""

usage() {
    cat <<'EOF'
usage: install.sh [install] [--yes] [--dry-run] [--profile work|personal] [--channel latest|stable]
                  [--tarball FILE] [--desktop|--no-desktop] [--mcp|--no-mcp] [--switch-from-source]
       install.sh status
Questions without a flag read the machine first, then the environment variable of the key
(NIER_CCFLARE_URL=... ./install.sh --yes --profile work), then ask.
EOF
}

die() { echo "error: $*" >&2; exit 1; }
say() { printf '%s\n' "$*"; }
note() { NOTES+=("$*"); }
short() { printf '%s' "${1/#"$HOME"/\~}"; }

act() {
    local text=$1
    shift
    if [ "$DRY" = 1 ]; then say "would: $text"; else say "$text"; "$@" </dev/null; fi
}

ask_yn() {
    local prompt=$1 def=$2 ans hint='[y/N]'
    [ "$def" = y ] && hint='[Y/n]'
    if [ "$INTERACTIVE" = 1 ]; then
        read -r -p "$prompt $hint " ans || ans=""
        ans=${ans:-$def}
    else
        ans=$def
    fi
    [[ $ans == [yY]* ]]
}

ask_text() {
    local prompt=$1 ans=""
    read -r -p "$prompt" ans || ans=""
    printf '%s' "$ans"
}

need_tmp() {
    if [ -z "$TMP" ]; then
        TMP=$(mktemp -d "${XDG_RUNTIME_DIR:-/tmp}/nier-install.XXXXXX")
        trap 'rm -rf "$TMP"' EXIT
    fi
}

envval() {
    [ -f "$ENV_FILE" ] || return 0
    { grep -E "^$1=" "$ENV_FILE" || true; } | tail -n 1 | sed 's/^[^=]*=//'
}

has_key() {
    [ -f "$ENV_FILE" ] && grep -qE "^$1=" "$ENV_FILE"
}

expand_home() {
    printf '%s' "$1" | sed -e "s#^~/#$HOME/#" -e "s#\([:=,]\)~/#\1$HOME/#g"
}

find_engine() {
    local d
    local IFS=:
    for d in $UNIT_PATH; do
        if [ -x "$d/$1" ] && [ ! -d "$d/$1" ]; then printf '%s' "$d/$1"; return 0; fi
    done
    return 1
}

pkg_hint() {
    local id="" like=""
    if [ -f /etc/os-release ]; then
        id=$(. /etc/os-release && printf '%s' "${ID:-}")
        like=$(. /etc/os-release && printf '%s' "${ID_LIKE:-}")
    fi
    case " $id $like " in
        *" arch "*) printf 'sudo pacman -S %s' "$1" ;;
        *" debian "*|*" ubuntu "*) printf 'sudo apt install %s' "$1" ;;
        *) printf 'install %s with your package manager' "$1" ;;
    esac
}

key_label() {
    case $1 in
        NIER_CCFLARE_URL) echo "ccflare URL of your company, for the usage meter" ;;
        NIER_CIEL_URL) echo "Ciel URL" ;;
        NIER_SIGNIN_USER) echo "Ciel user allowed to sign in" ;;
        NIER_AETHER_URL) echo "aether URL, for the usage meter" ;;
        NIER_HTTP_EXTRA) echo "extra address for the phone mirror proxy (ip:port)" ;;
        NIER_MIRROR_HOST_LABEL) echo "name of this computer" ;;
        NIER_LEGACY_ISSUES) echo "folder of the old issues" ;;
        NIER_DOCS_REPOS) echo "docs repos (colon list)" ;;
        NIER_READER_REPOS) echo "repos the reader shows (name=path:kind, comma list)" ;;
        NIER_DOCS_OTHER_HOSTS) echo "other computers (comma list)" ;;
        *) echo "" ;;
    esac
}

settle_usage() {
    local kind=aether url usage
    USAGE_URL_KEY=NIER_AETHER_URL
    USAGE_OFF=0
    if [ "$PROFILE" = work ]; then kind=ccflare; USAGE_URL_KEY=NIER_CCFLARE_URL; fi
    url=${ADD[$USAGE_URL_KEY]:-$(envval "$USAGE_URL_KEY")}
    usage=${ADD[NIER_USAGE]:-$(envval NIER_USAGE)}
    if [ -z "$url" ]; then
        USAGE_OFF=1
        [ "$usage" = "$kind" ] || return 0
        if [ -n "${ADD[NIER_USAGE]:-}" ]; then
            ADD[NIER_USAGE]=""
        else
            CHANGE[NIER_USAGE]=""
            CHANGE_ORDER+=(NIER_USAGE)
        fi
    elif [ -z "$usage" ] && [ -n "${ADD[$USAGE_URL_KEY]:-}" ] && has_key NIER_USAGE; then
        CHANGE[NIER_USAGE]=$kind
        CHANGE_ORDER+=(NIER_USAGE)
    fi
}

channel_url() {
    case $1 in
        latest) echo "https://github.com/$REPO/releases/download/latest" ;;
        stable) echo "https://github.com/$REPO/releases/latest/download" ;;
    esac
}

channel_of() {
    case $1 in
        "") echo off ;;
        */releases/download/latest) echo latest ;;
        */releases/latest/download) echo stable ;;
        *) echo custom ;;
    esac
}

missing_libs() {
    { ldd "$1" 2>&1 || true; } | awk '/not found/ {printf "%s ", $1}'
}

claude_json_path() {
    local v
    v=$(envval NIER_CLAUDE_JSON)
    printf '%s' "${v:-$HOME/.claude.json}"
}

topics_dir() {
    local v
    v=$(envval NIER_TOPICS)
    printf '%s' "${v:-$HOME/.local/share/nier/topics}"
}

scratch_dir() {
    local v
    v=$(envval NIER_SCRATCH)
    printf '%s' "${v:-$HOME/.cache/nier/topics}"
}

repos_dir() {
    local v
    v=$(envval NIER_REPOS)
    printf '%s' "${v:-$HOME/.cache/nier/repos}"
}

trusted_key() {
    [ -f "$CLAUDE_JSON" ] && awk -v key="    \"$1\": {" '
        $0 == key { inside = 1; next }
        inside && /^    }/ { exit }
        inside && /"hasTrustDialogAccepted": true/ { ok = 1 }
        END { exit !ok }' "$CLAUDE_JSON"
}

is_trusted() {
    local p=$1
    case $p in /*) ;; *) trusted_key "$p"; return ;; esac
    while [ -n "$p" ]; do
        trusted_key "$p" && return 0
        p=${p%/*}
    done
    trusted_key /
}

backup_file() {
    local rel=${1#"$HOME"/}
    mkdir -p "$BACKUP/$(dirname "$rel")"
    cp -p "$1" "$BACKUP/$rel"
}

link_atomic() {
    mkdir -p "$(dirname "$2")"
    rm -f "$2.new"
    ln -s "$1" "$2.new"
    mv -T "$2.new" "$2"
}

update_check() {
    local url=$1 out
    [ -n "$url" ] || return 0
    out=$(NIER_UPDATE_URL=$url timeout 20 "$2" update check 2>/dev/null </dev/null || true)
    LATEST_BUILD=$(printf '%s' "$out" | sed -n 's/.*"latest":"\([^"]*\)".*/\1/p')
    LATEST_AVAILABLE=$(printf '%s' "$out" | sed -n 's/.*"available":\(true\|false\).*/\1/p')
}

unit_state() {
    local dest=$UNIT_DIR/$1 want=$DIR/current/deploy/$1 shown
    if [ -L "$dest" ]; then
        if [ ! -e "$dest" ]; then shown="broken link"
        elif [ "$(readlink "$dest")" = "$want" ]; then shown=linked
        else shown="link elsewhere"; fi
    elif [ -e "$dest" ]; then
        if [ -f "$want" ] && cmp -s "$dest" "$want"; then shown=copy; else shown="copy (differs)"; fi
    else
        shown=missing
    fi
    printf '%s' "$shown"
}

status() {
    local build="" u e a mcp cmd n=0 s
    command -v systemctl >/dev/null || die "systemctl is needed"
    if [ -x "$DIR/current/nier" ]; then
        build=$(tr -d '[:space:]' < "$DIR/current/BUILD" 2>/dev/null || true)
        update_check "$(envval NIER_UPDATE_URL)" "$DIR/current/nier"
        say "installed: release ${build:-unknown} ($(channel_of "$(envval NIER_UPDATE_URL)"): ${LATEST_BUILD:-unknown})"
    else
        say "installed: no release in $(short "$DIR")"
    fi
    for u in "${UNITS[@]}"; do
        e=$(systemctl --user is-enabled "$u" 2>/dev/null || true)
        a=$(systemctl --user is-active "$u" 2>/dev/null || true)
        say "unit $u: $(unit_state "$u"), ${e:-unknown}/${a:-unknown}"
    done
    if [ -f "$ENV_FILE" ]; then
        say "nier.env: $(grep -oE '^[A-Za-z_][A-Za-z0-9_]*=' "$ENV_FILE" | tr -d '=' | tr '\n' ' ')"
    else
        say "nier.env: missing"
    fi
    CLAUDE_JSON=$(claude_json_path)
    for s in "$(topics_dir)" "$(scratch_dir)" "$(repos_dir)"; do
        if is_trusted "$s"; then say "trust $(short "$s"): yes"; else say "trust $(short "$s"): no"; fi
    done
    if cmd=$(find_engine claude) && mcp=$(timeout 20 "$cmd" mcp get nier 2>/dev/null </dev/null); then
        say "mcp nier: registered ($(printf '%s\n' "$mcp" | sed -n 's/^ *Command: //p'))"
    else
        say "mcp nier: not registered"
    fi
    for s in 32 64 128 256 512; do
        [ -L "$ICONS/${s}x${s}/apps/nier.png" ] && [ -e "$ICONS/${s}x${s}/apps/nier.png" ] && n=$((n + 1))
    done
    say "desktop: launcher $([ -f "$LAUNCHER" ] && echo present || echo absent), icons $n/5"
    say "linger: $(loginctl show-user "${USER:-$(id -un)}" -p Linger 2>/dev/null | sed 's/^Linger=//' || true)"
}

install_release() {
    local b=$BUILD_NEW rel=$DIR/releases/$BUILD_NEW
    mkdir -p "$DIR/releases"
    rm -rf "$rel.tmp"
    mkdir "$rel.tmp"
    tar -xzf "$archive" -C "$rel.tmp" --no-same-owner
    [ -x "$rel.tmp/nier" ] || die "the unpacked release has no nier binary"
    if [ -d "$rel" ]; then rm -rf "$rel.tmp"; else mv -T "$rel.tmp" "$rel"; fi
    link_atomic "releases/$b" "$DIR/current"
    if [ -f "$rel/nier-client" ]; then
        cp "$rel/nier-client" "$DIR/nier-client.tmp"
        chmod 755 "$DIR/nier-client.tmp"
        mv -f "$DIR/nier-client.tmp" "$DIR/nier-client"
    fi
}

relink_nier() {
    if [ -e "$BIN/nier" ] && [ ! -L "$BIN/nier" ]; then
        mkdir -p "$BACKUP/.local/bin"
        mv "$BIN/nier" "$BACKUP/.local/bin/nier"
    fi
    link_atomic "$DIR/current/nier" "$BIN/nier"
}

write_env() {
    local new=$ENV_FILE.new line key k
    mkdir -p "$(dirname "$ENV_FILE")"
    if [ -f "$ENV_FILE" ]; then backup_file "$ENV_FILE"; fi
    : > "$new"
    chmod 600 "$new"
    if [ -f "$ENV_FILE" ]; then
        while IFS= read -r line || [ -n "$line" ]; do
            key=${line%%=*}
            if [[ $key =~ ^[A-Za-z_][A-Za-z0-9_]*$ ]] && [[ $line == *=* ]] && [ -n "${CHANGE[$key]+x}" ]; then
                printf '%s=%s\n' "$key" "${CHANGE[$key]}"
            else
                printf '%s\n' "$line"
            fi
        done < "$ENV_FILE" > "$new"
    fi
    for k in "${ADD_ORDER[@]}"; do printf '%s=%s\n' "$k" "${ADD[$k]}" >> "$new"; done
    mv -f "$new" "$ENV_FILE"
}

repoint_wants() {
    local w target
    for w in "$UNIT_DIR"/*.wants/"$1"; do
        [ -L "$w" ] || continue
        target=$(readlink "$w")
        [ "$target" = "$UNIT_DIR/$1" ] && continue
        [[ $target == "$DIR"/* ]] || continue
        act "link $(short "$w") -> $(short "$UNIT_DIR/$1")" link_atomic "$UNIT_DIR/$1" "$w"
    done
}

link_unit() {
    if [ -e "$1" ] && [ ! -L "$1" ]; then
        if ! cmp -s "$1" "$RELEASE_DIR/deploy/$2"; then backup_file "$1"; fi
    fi
    link_atomic "$DIR/current/deploy/$2" "$1"
}

render_desktop() {
    local line
    while IFS= read -r line; do
        case $line in
            Exec=*) printf 'Exec=%s\n%s\n' "$BIN/nier-client" "$DESKTOP_MARKER" ;;
            *) printf '%s\n' "$line" ;;
        esac
    done < "$RELEASE_DIR/desktop/nier.desktop"
}

write_desktop() {
    mkdir -p "$(dirname "$LAUNCHER")"
    if [ -f "$LAUNCHER" ]; then backup_file "$LAUNCHER"; fi
    render_desktop > "$LAUNCHER.new"
    mv -f "$LAUNCHER.new" "$LAUNCHER"
}

refresh_desktop_caches() {
    if command -v update-desktop-database >/dev/null; then update-desktop-database "$HOME/.local/share/applications" || true; fi
    if command -v gtk-update-icon-cache >/dev/null; then gtk-update-icon-cache -q -t "$ICONS" || true; fi
}

link_icon() {
    if [ -e "$2" ] && [ ! -L "$2" ]; then backup_file "$2"; fi
    link_atomic "$1" "$2"
}

remove_launcher() {
    local s
    backup_file "$LAUNCHER"
    rm -f "$LAUNCHER"
    for s in 32 64 128 256 512; do
        if [ -L "$ICONS/${s}x${s}/apps/nier.png" ] && [[ $(readlink "$ICONS/${s}x${s}/apps/nier.png") == "$DIR"/* ]]; then
            rm -f "$ICONS/${s}x${s}/apps/nier.png"
        fi
    done
}

main() {
    while [ $# -gt 0 ]; do
        case $1 in
            install|status) CMD=$1 ;;
            -y|--yes) YES=1 ;;
            --dry-run) DRY=1 ;;
            --profile) [ $# -ge 2 ] || die "--profile needs work or personal"; PROFILE=$2; shift ;;
            --channel) [ $# -ge 2 ] || die "--channel needs latest or stable"; CHANNEL=$2; shift ;;
            --tarball) [ $# -ge 2 ] || die "--tarball needs a file"; TARBALL=$2; shift ;;
            --desktop) DESKTOP=yes ;;
            --no-desktop) DESKTOP=no ;;
            --mcp) MCP=yes ;;
            --no-mcp) MCP=no ;;
            --switch-from-source) SWITCH=1 ;;
            -h|--help) usage; exit 0 ;;
            *) usage >&2; die "unknown argument $1" ;;
        esac
        shift
    done
    case $PROFILE in ""|work|personal) ;; *) die "--profile is work or personal" ;; esac
    case $CHANNEL in ""|latest|stable) ;; *) die "--channel is latest or stable" ;; esac

    if [ "$CMD" = status ]; then
        status
        exit 0
    fi

    INTERACTIVE=0
    if [ -t 0 ] && [ -t 1 ] && [ "$YES" = 0 ]; then INTERACTIVE=1; fi
    if [ "$INTERACTIVE" = 0 ] && [ "$YES" = 0 ] && [ "$DRY" = 0 ]; then
        die "stdin is not a terminal: run it as bash <(curl -fsSL https://github.com/$REPO/releases/download/latest/install.sh) to answer the questions, or add --yes"
    fi

    [ "$(uname -s)" = Linux ] && [ "$(uname -m)" = x86_64 ] || die "releases are built for x86_64 Linux only (found $(uname -s) $(uname -m)); build from source (README, Build)"
    GLIBC=$(getconf GNU_LIBC_VERSION 2>/dev/null | awk '{print $2}' || true)
    if [ -z "$GLIBC" ] || [ "$(printf '%s\n2.39\n' "$GLIBC" | sort -V | head -n 1)" != 2.39 ]; then
        die "releases need glibc 2.39 or newer (built on ubuntu-24.04), found ${GLIBC:-none}; build from source (README, Build)"
    fi
    for c in curl tar sha256sum systemctl; do command -v "$c" >/dev/null || die "$c is needed"; done
    systemctl --user show-environment >/dev/null 2>&1 || die "no user systemd session (ssh without login session?)"
    for c in curl tmux; do
        [ -x "/usr/bin/$c" ] || die "/usr/bin/$c is missing (the units call it): $(pkg_hint "tmux curl")"
    done
    CLAUDE_BIN=$(find_engine claude || true)
    if [ -z "$CLAUDE_BIN" ]; then
        elsewhere=$(command -v claude || true)
        if [ -n "$elsewhere" ]; then
            die "claude is at $elsewhere, outside the PATH of the Nier unit ($UNIT_PATH): link it into ~/.local/bin"
        fi
        die "claude not found in the PATH of the Nier unit ($UNIT_PATH): install Claude Code first"
    fi
    CLAUDE_JSON=$(claude_json_path)
    [ -f "$CLAUDE_JSON" ] || die "$(short "$CLAUDE_JSON") not found: run claude once and sign in, then run this again"

    OS_ID=$(. /etc/os-release 2>/dev/null && printf '%s' "${ID:-linux}" || echo linux)
    LINGER=$(loginctl show-user "${USER:-$(id -un)}" -p Linger 2>/dev/null | sed 's/^Linger=//' || true)
    say "system: $OS_ID x86_64, glibc $GLIBC, systemd user session ok, linger ${LINGER:-unknown}"
    if [ "$LINGER" = no ]; then
        note "Nier stops when you log out; loginctl enable-linger keeps it running"
    fi
    found=claude
    missing=""
    for e in pi codex agy; do
        if find_engine "$e" >/dev/null; then found="$found, $e"; else missing="$missing${missing:+, }$e"; fi
    done
    say "engines: $found${missing:+; not found: $missing}"

    BUILD_INSTALLED=""
    RELEASE_DIR=""
    NEW_INSTALL=0
    if [ -x "$DIR/current/nier" ]; then
        RELEASE_DIR=$(readlink -f "$DIR/current")
        BUILD_INSTALLED=$(tr -d '[:space:]' < "$DIR/current/BUILD" 2>/dev/null || true)
    else
        NEW_INSTALL=1
    fi

    SOURCE_BUILD=0
    if [ -e "$BIN/nier" ] || [ -L "$BIN/nier" ]; then
        if [ "$(readlink "$BIN/nier" 2>/dev/null || true)" != "$DIR/current/nier" ]; then SOURCE_BUILD=1; fi
    fi
    if [ "$SOURCE_BUILD" = 1 ] && [ "$SWITCH" = 0 ]; then
        target=$(readlink -f "$BIN/nier" 2>/dev/null || echo "$BIN/nier")
        if [ "$INTERACTIVE" = 1 ] && ask_yn "This machine runs Nier from $(short "$target") (a source build). Switch it to releases?" n; then
            SWITCH=1
        else
            die "this machine runs Nier from $(short "$target") (a source build); nothing changed. Run ./install.sh --switch-from-source to move it to releases"
        fi
    fi

    PROFILE_FROM=""
    if [ -n "$PROFILE" ]; then
        PROFILE_FROM="from --profile"
    fi
    usage_now=$(envval NIER_USAGE)
    if [ -n "$usage_now" ]; then
        case $usage_now in ccflare) from_env=work ;; aether) from_env=personal ;; *) from_env="" ;; esac
        if [ -n "$from_env" ] && [ -n "$PROFILE" ] && [ "$PROFILE" != "$from_env" ]; then
            die "nier.env has NIER_USAGE=$usage_now ($from_env) but --profile $PROFILE was given: change NIER_USAGE yourself first"
        fi
        if [ -z "$PROFILE" ] && [ -n "$from_env" ]; then PROFILE=$from_env; PROFILE_FROM="from NIER_USAGE"; fi
    elif [ -z "$PROFILE" ] && has_key NIER_USAGE; then
        if [ "$(envval NIER_PERMISSION_JUDGE)" = external ]; then PROFILE=work; else PROFILE=personal; fi
        PROFILE_FROM="from nier.env"
    fi
    if [ -z "$PROFILE" ]; then
        default=personal
        if find_engine concierge >/dev/null; then default=work; fi
        if [ "$INTERACTIVE" = 1 ]; then
            say "Setup:"
            say "  1) work: usage from ccflare (key by concierge), permissions answered by garde-fou, La Poste"
            say "  2) personal: your own Claude account; aether usage, Ciel sign-in and phone mirror are optional"
            ans=$(ask_text "Choose 1 or 2 [$([ "$default" = work ] && echo 1 || echo 2)]: ")
            case $ans in 1) PROFILE=work ;; 2) PROFILE=personal ;; *) PROFILE=$default ;; esac
            PROFILE_FROM=asked
        else
            PROFILE=$default
            PROFILE_FROM=default
        fi
    fi

    URL_NOW=$(envval NIER_UPDATE_URL)
    URL_TARGET=""
    if [ -n "$CHANNEL" ]; then
        URL_TARGET=$(channel_url "$CHANNEL")
        CHANNEL_FROM="from --channel"
    elif [ -n "$URL_NOW" ]; then
        URL_TARGET=$URL_NOW
        CHANNEL_FROM="from NIER_UPDATE_URL"
        if [ -n "${NIER_UPDATE_URL:-}" ] && [ "${NIER_UPDATE_URL%/}" != "$URL_NOW" ]; then
            note "NIER_UPDATE_URL in the environment differs from $(short "$ENV_FILE"): kept the file's value (--channel changes it)"
        fi
    elif has_key NIER_UPDATE_URL; then
        CHANNEL_FROM="from nier.env"
    elif [ -n "${NIER_UPDATE_URL:-}" ]; then
        URL_TARGET=${NIER_UPDATE_URL%/}
        CHANNEL_FROM="from the NIER_UPDATE_URL variable"
    elif [ "$INTERACTIVE" = 1 ]; then
        say "Updates:"
        say "  1) every push to main (latest)"
        say "  2) tagged versions only (stable)"
        ans=$(ask_text "Choose 1 or 2 [1]: ")
        case $ans in 2) URL_TARGET=$(channel_url stable) ;; *) URL_TARGET=$(channel_url latest) ;; esac
        CHANNEL_FROM=asked
    else
        URL_TARGET=$(channel_url latest)
        CHANNEL_FROM=default
    fi
    CHANNEL_NAME=$(channel_of "$URL_TARGET")

    if [ "$NEW_INSTALL" = 1 ]; then
        need_tmp
        if [ -n "$TARBALL" ]; then
            [ -f "$TARBALL" ] && [ -f "$TARBALL.sha256" ] || die "--tarball needs the file and its .sha256 next to it"
            archive=$TARBALL
            sumfile=$TARBALL.sha256
            from="$(short "$TARBALL")"
        else
            [ -n "$URL_TARGET" ] || die "updates are off in nier.env: give --tarball or --channel"
            archive=$TMP/$ARCHIVE
            sumfile=$TMP/$ARCHIVE.sha256
            from=$URL_TARGET
            curl -fsSL -o "$archive" "$from/$ARCHIVE" || die "could not download $from/$ARCHIVE"
            curl -fsSL -o "$sumfile" "$from/$ARCHIVE.sha256" || die "could not download $from/$ARCHIVE.sha256"
        fi
        want=$(awk '{print $1; exit}' "$sumfile")
        have=$(sha256sum "$archive" | awk '{print $1}')
        [ -n "$want" ] && [ "$want" = "$have" ] || die "sha256 mismatch for $from (expected ${want:-nothing}, got $have); nothing was written"
        SRC_PKG=$TMP/pkg
        mkdir "$SRC_PKG"
        tar -xzf "$archive" -C "$SRC_PKG" --no-same-owner
        BUILD_NEW=$(tr -d '[:space:]' < "$SRC_PKG/BUILD" 2>/dev/null || true)
        [[ $BUILD_NEW =~ ^[A-Za-z0-9._-]+$ ]] || die "the archive has no valid BUILD file"
        [ -x "$SRC_PKG/nier" ] || die "the archive has no nier binary"
        "$SRC_PKG/nier" --help >/dev/null 2>&1 || die "the nier binary of this release does not run here (glibc $GLIBC): build from source (README, Build)"
        RELEASE_DIR=$SRC_PKG
        say "release: $BUILD_NEW from $from (sha256 ok)"
    else
        update_check "$URL_TARGET" "$DIR/current/nier"
        newer=""
        if [ "${LATEST_AVAILABLE:-}" = true ]; then
            newer=" (newer: $LATEST_BUILD, use Update in Settings or nier update apply)"
        fi
        say "installed: release $BUILD_INSTALLED$newer"
        if [ -n "$TARBALL" ]; then note "--tarball ignored: a release is already installed (nier update apply changes versions)"; fi
    fi
    say "profile: $PROFILE ($PROFILE_FROM)   updates: $CHANNEL_NAME ($CHANNEL_FROM)"

    declare -gA ADD=() CHANGE=()
    ADD_ORDER=()
    CHANGE_ORDER=()
    FIXED=()
    template=$RELEASE_DIR/deploy/$PROFILE.env.example
    [ -f "$template" ] || die "$(short "$template") is missing in this release"
    while IFS= read -r line <&3; do
        case $line in ''|'#'*) continue ;; esac
        key=${line%%=*}
        val=${line#*=}
        label=$(key_label "$key")
        given=${!key:-}
        if [ -n "$label" ]; then
            if [ -n "$given" ]; then
                new=$(expand_home "$given")
                if has_key "$key"; then
                    [ "$(envval "$key")" = "$new" ] || note "$key in the environment differs from $(short "$ENV_FILE"): kept the file's value"
                    continue
                fi
            elif has_key "$key"; then
                continue
            elif [ "$key" = NIER_MIRROR_HOST_LABEL ]; then
                new=$(uname -n)
                if [ "$INTERACTIVE" = 1 ]; then
                    ans=$(ask_text "$label ($key, Enter for $new): ")
                    new=${ans:-$new}
                fi
            elif [ "$INTERACTIVE" = 1 ]; then
                ans=$(ask_text "$label ($key, Enter to leave it off): ")
                [ -n "$ans" ] || continue
                new=$(expand_home "$ans")
            else
                continue
            fi
        else
            [ -f "$ENV_FILE" ] && continue
            case $val in *'<'*) continue ;; esac
            new=$val
            FIXED+=("$key")
        fi
        if has_key "$key"; then
            [ "$(envval "$key")" = "$new" ] && continue
            CHANGE[$key]=$new
            CHANGE_ORDER+=("$key")
        else
            ADD[$key]=$new
            ADD_ORDER+=("$key")
        fi
    done 3< "$template"
    settle_usage
    if has_key NIER_UPDATE_URL; then
        if [ "$URL_NOW" != "$URL_TARGET" ]; then CHANGE[NIER_UPDATE_URL]=$URL_TARGET; CHANGE_ORDER+=(NIER_UPDATE_URL); fi
    else
        ADD[NIER_UPDATE_URL]=$URL_TARGET
        ADD_ORDER+=(NIER_UPDATE_URL)
    fi
    if [ "${#ADD_ORDER[@]}" -gt 0 ] || [ "${#CHANGE_ORDER[@]}" -gt 0 ]; then
        summary=""
        [ "${#ADD_ORDER[@]}" -gt 0 ] && summary="add ${ADD_ORDER[*]}"
        [ "${#CHANGE_ORDER[@]}" -gt 0 ] && summary="$summary${summary:+; }change ${CHANGE_ORDER[*]}"
        say "nier.env: $summary"
    fi
    if [ "$PROFILE" = work ] && ! find_engine concierge >/dev/null; then
        note "work profile without concierge: no usage meter, no model list (NIER_CCFLARE_KEY_COMMAND, NIER_MODELS_COMMAND)"
    fi
    if [ "$USAGE_OFF" = 1 ]; then
        note "no $USAGE_URL_KEY: no usage meter, Nier runs on the account claude is signed in to (run this again with $USAGE_URL_KEY=... to turn it on)"
    elif [ "$PROFILE" = personal ] && [ ! -f "$HOME/.config/aether/key" ]; then
        note "personal profile without ~/.config/aether/key: no usage meter"
    fi

    LAUNCHER_NOW=0
    [ -f "$LAUNCHER" ] && LAUNCHER_NOW=1
    DESKTOP_OK=0
    DESKTOP_WHY=""
    if [ ! -f "$RELEASE_DIR/desktop/nier.desktop" ]; then
        DESKTOP_WHY="this release has no desktop entry (built before they were shipped)"
    elif [ ! -f "$RELEASE_DIR/nier-client" ]; then
        DESKTOP_WHY="this release has no desktop client"
    elif [ -z "${WAYLAND_DISPLAY:-}${DISPLAY:-}" ]; then
        DESKTOP_WHY="no graphical session"
    else
        libs=$(missing_libs "$RELEASE_DIR/nier-client")
        if [ -n "$libs" ]; then
            DESKTOP_WHY="missing libraries: $libs(Ubuntu: sudo apt install libwebkit2gtk-4.1-0 libayatana-appindicator3-1)"
        else
            DESKTOP_OK=1
        fi
    fi
    WANT_DESKTOP=0
    REMOVE_DESKTOP=0
    if [ "$DESKTOP" = no ]; then
        if [ "$LAUNCHER_NOW" = 1 ]; then
            if grep -qxF "$DESKTOP_MARKER" "$LAUNCHER"; then
                REMOVE_DESKTOP=1
            else
                note "$(short "$LAUNCHER") is not the launcher Nier installed: left as is"
            fi
        fi
    elif [ "$DESKTOP_OK" = 1 ]; then
        if [ "$DESKTOP" = yes ] || [ "$LAUNCHER_NOW" = 1 ]; then
            WANT_DESKTOP=1
        elif ask_yn "Install the desktop app (Nier in the app menu)?" y; then
            WANT_DESKTOP=1
        fi
    else
        note "desktop launcher and icons left as they are: $DESKTOP_WHY"
    fi

    MCP_STATE=absent
    MCP_COMMAND=""
    if mcp_out=$(timeout 20 "$CLAUDE_BIN" mcp get nier 2>/dev/null </dev/null); then
        MCP_STATE=present
        MCP_COMMAND=$(printf '%s\n' "$mcp_out" | sed -n 's/^ *Command: //p' | head -n 1)
    fi
    WANT_MCP=0
    REMOVE_MCP=0
    if [ "$MCP_STATE" = present ]; then
        if [ "$MCP" = no ]; then
            if [ "$MCP_COMMAND" = "$BIN/nier" ]; then REMOVE_MCP=1; else note "MCP server nier uses another command ($MCP_COMMAND): left as is"; fi
        elif [ "$MCP_COMMAND" != "$BIN/nier" ]; then
            note "MCP server nier uses another command ($MCP_COMMAND): left as is"
        fi
    elif [ "$MCP" = yes ]; then
        WANT_MCP=1
    elif [ "$MCP" != no ] && ask_yn "Add Nier's tools to your own Claude Code sessions (claude mcp add -s user)?" y; then
        WANT_MCP=1
    fi

    MIRROR_CONFIG=$(envval NIER_MIRROR_CONFIG)
    MIRROR_CONFIG=${MIRROR_CONFIG:-$HOME/.config/nier/mirror.json}
    UNITS_NOW=("${UNITS[@]}")
    ENABLE_NOW=("${ENABLE[@]}")
    if [ -f "$MIRROR_CONFIG" ] && [ -f "$RELEASE_DIR/deploy/nier-mirror-push.timer" ]; then
        UNITS_NOW+=(nier-mirror-push.service nier-mirror-push.timer)
        ENABLE_NOW+=(nier-mirror-push.timer)
    fi

    if [ "$WANT_DESKTOP" = 1 ]; then say "desktop: install the launcher and icons"; fi
    if [ "$REMOVE_DESKTOP" = 1 ]; then say "desktop: remove the launcher and icons"; fi
    if [ "$WANT_MCP" = 1 ]; then say "mcp: register nier in your Claude Code (user scope)"; fi
    if [ "$REMOVE_MCP" = 1 ]; then say "mcp: remove nier from your Claude Code (user scope)"; fi
    if [ "$DRY" = 0 ] && [ "$INTERACTIVE" = 1 ]; then
        ask_yn "continue?" n || { say "nothing changed"; exit 1; }
    fi

    WAS_ACTIVE=0
    systemctl --user is-active --quiet nier.service 2>/dev/null && WAS_ACTIVE=1
    RESTART=0

    if [ "$NEW_INSTALL" = 1 ]; then
        act "install release $BUILD_NEW into $(short "$DIR")/releases/$BUILD_NEW, current -> releases/$BUILD_NEW" install_release
        BUILD_INSTALLED=$BUILD_NEW
        if [ "$DRY" = 0 ]; then RELEASE_DIR=$DIR/current; fi
    fi

    if [ "$(readlink "$BIN/nier" 2>/dev/null || true)" != "$DIR/current/nier" ]; then
        act "link $(short "$BIN/nier") -> $(short "$DIR/current/nier")" relink_nier
        if [ "$WAS_ACTIVE" = 1 ]; then RESTART=1; fi
    fi
    if [ "$WANT_DESKTOP" = 1 ] && [ "$(readlink "$BIN/nier-client" 2>/dev/null || true)" != "$DIR/nier-client" ]; then
        act "link $(short "$BIN/nier-client") -> $(short "$DIR/nier-client")" link_atomic "$DIR/nier-client" "$BIN/nier-client"
    fi

    if [ "${#ADD_ORDER[@]}" -gt 0 ] || [ "${#CHANGE_ORDER[@]}" -gt 0 ]; then
        for k in "${CHANGE_ORDER[@]}"; do note "changed $k in $(short "$ENV_FILE")"; done
        act "write $(short "$ENV_FILE") (0600$([ -f "$ENV_FILE" ] && echo ", previous copy in $(short "$BACKUP")"))" write_env
        RESTART=1
    fi

    UNITS_CHANGED=0
    declare -A FRESH=() MASKED=()
    for u in "${UNITS_NOW[@]}"; do
        dest=$UNIT_DIR/$u
        want=$DIR/current/deploy/$u
        suffix=""
        if [ "$(readlink "$dest" 2>/dev/null || true)" = /dev/null ]; then
            MASKED[$u]=1
            note "$u is masked: left as is"
            continue
        fi
        if [ ! -e "$dest" ] && [ ! -L "$dest" ]; then FRESH[$u]=1; fi
        if [ -L "$dest" ]; then
            [ "$(readlink "$dest")" = "$want" ] && continue
            old=$(readlink "$dest")
            if [ -e "$dest" ]; then suffix=" (was a link to ${old#"$DIR"/})"; else suffix=" (was a broken link to ${old#"$DIR"/})"; fi
            if ! { [ -e "$dest" ] && cmp -s "$dest" "$RELEASE_DIR/deploy/$u"; }; then
                [ "$u" = nier.service ] && RESTART=1
            fi
        elif [ -e "$dest" ]; then
            if cmp -s "$dest" "$RELEASE_DIR/deploy/$u"; then
                suffix=" (replaces an identical copy)"
            else
                suffix=" (replaces your copy, saved in $(short "$BACKUP"))"
                note "your previous $u is in $(short "$BACKUP"); put local changes in a drop-in (systemctl --user edit ${u%.*})"
                [ "$u" = nier.service ] && RESTART=1
            fi
        fi
        act "link $(short "$dest") -> $(short "$want")$suffix" link_unit "$dest" "$u"
        UNITS_CHANGED=1
    done
    if [ "$UNITS_CHANGED" = 1 ]; then act "run systemctl --user daemon-reload" systemctl --user daemon-reload; fi
    STARTED=0
    for u in "${ENABLE_NOW[@]}"; do
        [ -z "${MASKED[$u]+x}" ] || continue
        state=$(systemctl --user is-enabled "$u" 2>/dev/null || true)
        case $state in
            enabled|enabled-runtime) ;;
            masked*) note "$u is masked: left as is"; continue ;;
            *)
                if [ -n "${FRESH[$u]+x}" ]; then
                    act "run systemctl --user enable --now $u" systemctl --user enable --now "$u"
                    [ "$u" = nier.service ] && STARTED=1
                else
                    note "$u is not enabled: left as is (systemctl --user enable --now $u)"
                    continue
                fi
                ;;
        esac
        repoint_wants "$u"
    done
    if [ "$RESTART" = 1 ] && [ "$WAS_ACTIVE" = 1 ] && [ "$STARTED" = 0 ]; then
        if ask_yn "restart Nier now?" y; then
            act "run systemctl --user restart nier.service" systemctl --user restart nier.service
        else
            note "restart Nier later: systemctl --user restart nier.service"
        fi
    fi

    trust_missing=0
    for s in "$(topics_dir)" "$(scratch_dir)" "$(repos_dir)"; do
        is_trusted "$s" || trust_missing=1
    done
    if [ "$trust_missing" = 1 ]; then
        if [ "$DRY" = 1 ]; then
            say "would: run nier migrate trust (adds the topics, scratch and repos folders to $(short "$CLAUDE_JSON"), after a backup)"
        else
            need_tmp
            mkdir -p "$TMP/trust"
            trust_env=(NIER_DB="$TMP/trust/nier.db" NIER_CLAUDE_JSON="$CLAUDE_JSON" NIER_TOPICS="$(topics_dir)" NIER_SCRATCH="$(scratch_dir)" NIER_REPOS="$(repos_dir)")
            while :; do
                say "run nier migrate trust"
                if out=$(env "${trust_env[@]}" "$DIR/current/nier" migrate trust 2>&1 </dev/null); then
                    [ -z "$out" ] || printf '%s\n' "$out"
                    break
                fi
                [ -z "$out" ] || printf '%s\n' "$out"
                if [ "$INTERACTIVE" = 1 ] && [[ $out == *"TRUST refused"* ]]; then
                    ans=$(ask_text "Claude Code is running: quit it and press Enter, or type s to skip: ")
                    if [ "$ans" = s ]; then
                        note "folders not trusted yet: quit Claude Code, then run nier migrate trust"
                        break
                    fi
                else
                    note "folders not trusted yet: quit every claude process, then run nier migrate trust"
                    break
                fi
            done
        fi
    fi

    if [ "$WANT_DESKTOP" = 1 ]; then
        changed=0
        if [ ! -f "$LAUNCHER" ] || [ "$(render_desktop)" != "$(cat "$LAUNCHER")" ]; then
            suffix=""
            if [ -f "$LAUNCHER" ]; then suffix=" (replaces your file, saved in $(short "$BACKUP"))"; fi
            act "write $(short "$LAUNCHER")$suffix" write_desktop
            changed=1
        fi
        for s in 32 64 128 256 512; do
            icon=$ICONS/${s}x${s}/apps/nier.png
            want=$DIR/current/desktop/icons/$s.png
            if [ "$(readlink "$icon" 2>/dev/null || true)" != "$want" ]; then
                old=""
                if [ -L "$icon" ]; then old=" (was a link to $(readlink "$icon"))"; fi
                if [ -e "$icon" ] && [ ! -L "$icon" ]; then old=" (replaces your file, saved in $(short "$BACKUP"))"; fi
                act "link $(short "$icon") -> $(short "$want")$old" link_icon "$want" "$icon"
                changed=1
            fi
        done
        if [ "$changed" = 1 ]; then act "run update-desktop-database and gtk-update-icon-cache" refresh_desktop_caches; fi
    elif [ "$REMOVE_DESKTOP" = 1 ]; then
        act "remove $(short "$LAUNCHER") (copy in $(short "$BACKUP")) and the icons linked into $(short "$DIR")" remove_launcher
    fi

    if [ "$WANT_MCP" = 1 ]; then
        act "run claude mcp add -s user nier -- $BIN/nier mcp" "$CLAUDE_BIN" mcp add -s user nier -- "$BIN/nier" mcp
    elif [ "$REMOVE_MCP" = 1 ]; then
        act "run claude mcp remove nier -s user" "$CLAUDE_BIN" mcp remove nier -s user
    fi

    HEALTH_ADDR=$(envval NIER_HTTP)
    HEALTH_ADDR=${HEALTH_ADDR:-127.0.0.1:7340}
    if [ "$DRY" = 0 ] && [ "$WAS_ACTIVE" = 0 ] && [ "$STARTED" = 0 ]; then
        note "nier.service was not running before this run and was not started: health check skipped (systemctl --user start nier.service)"
    elif [ "$DRY" = 0 ]; then
        answered=""
        deadline=$((SECONDS + 60))
        while [ "$SECONDS" -lt "$deadline" ]; do
            wait_left=$((deadline - SECONDS))
            if body=$(curl -fsS -m "$((wait_left < 5 ? wait_left : 5))" "http://$HEALTH_ADDR/api/health" 2>/dev/null); then
                answered=$(printf '%s' "$body" | sed -n 's/.*"build":"\([^"]*\)".*/\1/p')
                break
            fi
            sleep 1
        done
        if [ -z "$answered" ]; then
            for n in "${NOTES[@]}"; do say "note: $n"; done
            die "Nier did not answer http://$HEALTH_ADDR/api/health within 60 s: journalctl --user -u nier"
        fi
        say "health: Nier answers, build $answered"
        if [ "$answered" != "$BUILD_INSTALLED" ]; then note "the running build ($answered) is not the installed one ($BUILD_INSTALLED): restart Nier"; fi
    fi

    for n in "${NOTES[@]}"; do say "note: $n"; done
    if [ "$DRY" = 1 ]; then say "dry run, nothing changed"; else say "done"; fi
}

main "$@"

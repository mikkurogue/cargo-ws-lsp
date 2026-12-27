#!/bin/sh
# Install cargo-ws-lsp from a GitHub release, verifying its SHA-256 checksum.
#
#   curl -fsSL https://raw.githubusercontent.com/mikkurogue/cargo-ws-lsp/master/install.sh | sh
#   curl -fsSL .../install.sh | sh -s -- --version 0.1.0 --dir /usr/local/bin
#
# Options (or environment variables):
#   --version TAG   release to install       (CARGO_WS_LSP_VERSION, default: latest)
#   --dir DIR       where to put the binary  (CARGO_WS_LSP_DIR, default: ~/.local/bin)
# CARGO_WS_LSP_BASE_URL overrides the download location (mirrors, testing).

set -eu

REPO="mikkurogue/cargo-ws-lsp"
BIN="cargo-ws-lsp"
VERSION="${CARGO_WS_LSP_VERSION:-latest}"
INSTALL_DIR="${CARGO_WS_LSP_DIR:-$HOME/.local/bin}"

while [ $# -gt 0 ]; do
    case "$1" in
        --version) VERSION="${2:?--version needs a value}"; shift 2 ;;
        --dir) INSTALL_DIR="${2:?--dir needs a value}"; shift 2 ;;
        -h | --help) sed -n '2,10p' "$0" 2>/dev/null; exit 0 ;;
        *) printf 'error: unknown option: %s\n' "$1" >&2; exit 1 ;;
    esac
done

# --- output -----------------------------------------------------------------
# The UI goes to stderr. Animations only when stderr is a terminal, so logs
# and CI output stay plain.

if [ -t 2 ] && [ "${TERM:-dumb}" != "dumb" ] && [ -z "${NO_COLOR:-}" ]; then
    FANCY=1
    C_DIM="$(printf '\033[2m')"; C_BOLD="$(printf '\033[1m')"; C_RESET="$(printf '\033[0m')"
    C_GREEN="$(printf '\033[32m')"; C_RED="$(printf '\033[31m')"; C_CYAN="$(printf '\033[36m')"
    C_MAGENTA="$(printf '\033[35m')"
else
    FANCY=0
    C_DIM=""; C_BOLD=""; C_RESET=""; C_GREEN=""; C_RED=""; C_CYAN=""; C_MAGENTA=""
fi

cursor_hide() { [ "$FANCY" = 1 ] && printf '\033[?25l' >&2 || true; }
cursor_show() { [ "$FANCY" = 1 ] && printf '\033[?25h' >&2 || true; }
clear_line() { [ "$FANCY" = 1 ] && printf '\r\033[2K' >&2 || true; }

ok() { clear_line; printf '  %s✓%s %s\n' "$C_GREEN" "$C_RESET" "$*" >&2; }
err() {
    clear_line
    printf '  %s✗%s %s\n' "$C_RED" "$C_RESET" "$*" >&2
    exit 1
}

spinner_frame() {
    case $(($1 % 10)) in
        0) printf '⠋' ;; 1) printf '⠙' ;; 2) printf '⠹' ;; 3) printf '⠸' ;; 4) printf '⠼' ;;
        5) printf '⠴' ;; 6) printf '⠦' ;; 7) printf '⠧' ;; 8) printf '⠇' ;; *) printf '⠏' ;;
    esac
}

# repeat CHAR COUNT
repeat() {
    n=$2
    while [ "$n" -gt 0 ]; do printf '%s' "$1"; n=$((n - 1)); done
}

# Human-readable size of N bytes, one decimal: 1.4 MB
human() {
    awk -v b="$1" 'BEGIN {
        split("B KB MB GB", u); i = 1
        while (b >= 1024 && i < 4) { b /= 1024; i++ }
        printf (i == 1 ? "%d %s" : "%.1f %s"), b, u[i]
    }'
}

# Run "$@" in the background with a spinner and LABEL; fail with LABEL.
step() {
    label="$1"; shift
    if [ "$FANCY" = 0 ]; then
        printf '  · %s\n' "$label" >&2
        "$@" || err "$label failed"
        return
    fi
    "$@" &
    pid=$!
    i=0
    while kill -0 "$pid" 2>/dev/null; do
        printf '\r\033[2K  %s%s%s %s' "$C_CYAN" "$(spinner_frame $i)" "$C_RESET" "$label" >&2
        i=$((i + 1))
        sleep 0.08
    done
    wait "$pid" || err "$label failed"
}

# Download URL to FILE with an animated progress bar.
download() {
    url="$1"; out="$2"; label="$3"
    if [ "$FANCY" = 0 ] || [ "$FETCH" != curl ]; then
        step "$label" fetch "$url" "$out"
        return
    fi

    # Size after redirects (GitHub sends release assets via a CDN redirect).
    total=$(curl -fsSLI "$url" 2>/dev/null | tr -d '\r' |
        awk 'tolower($1) == "content-length:" { n = $2 } END { print n + 0 }')

    : > "$out"
    curl -fsSL --retry 3 -o "$out" "$url" 2>/dev/null &
    pid=$!
    width=28
    i=0
    while kill -0 "$pid" 2>/dev/null; do
        draw_bar "$label" "$(wc -c < "$out" | tr -d ' ')" "$total" "$i" "$width"
        i=$((i + 1))
        sleep 0.08
    done
    wait "$pid" || err "$label failed: $url"
    size=$(wc -c < "$out" | tr -d ' ')
    draw_bar "$label" "$size" "$size" "$i" "$width"
}

# draw_bar LABEL DONE TOTAL FRAME WIDTH
draw_bar() {
    if [ "$3" -gt 0 ]; then
        pct=$(($2 * 100 / $3))
        [ "$pct" -gt 100 ] && pct=100
        filled=$((pct * $5 / 100))
        bar="${C_MAGENTA}$(repeat '█' "$filled")${C_DIM}$(repeat '░' $(($5 - filled)))${C_RESET}"
        info="$(printf '%3d%%' "$pct")  ${C_DIM}$(human "$2") / $(human "$3")${C_RESET}"
    else
        # Unknown size: a block bouncing across the bar.
        span=$(($5 - 4))
        pos=$(($4 % (2 * span)))
        [ "$pos" -ge "$span" ] && pos=$((2 * span - pos))
        bar="${C_DIM}$(repeat '░' "$pos")${C_MAGENTA}████${C_DIM}$(repeat '░' $((span - pos)))${C_RESET}"
        info="${C_DIM}$(human "$2")${C_RESET}"
    fi
    printf '\r\033[2K  %s%s%s %s %s %s' "$C_CYAN" "$(spinner_frame "$4")" "$C_RESET" \
        "$1" "$bar" "$info" >&2
}

# --- platform and tools -------------------------------------------------------

case "$(uname -s)" in
    Linux) os="unknown-linux-musl" ;;
    Darwin) os="apple-darwin" ;;
    MINGW* | MSYS* | CYGWIN*) err "on Windows, use PowerShell: irm https://raw.githubusercontent.com/$REPO/master/install.ps1 | iex" ;;
    *) err "unsupported OS $(uname -s); build from source: cargo install --git https://github.com/$REPO" ;;
esac
case "$(uname -m)" in
    x86_64 | amd64) arch="x86_64" ;;
    aarch64 | arm64) arch="aarch64" ;;
    *) err "unsupported architecture $(uname -m)" ;;
esac
target="$arch-$os"
asset="$BIN-$target.tar.gz"

if [ -n "${CARGO_WS_LSP_BASE_URL:-}" ]; then
    base="$CARGO_WS_LSP_BASE_URL"
elif [ "$VERSION" = latest ]; then
    base="https://github.com/$REPO/releases/latest/download"
else
    base="https://github.com/$REPO/releases/download/$VERSION"
fi

if command -v curl >/dev/null 2>&1; then
    FETCH=curl
    fetch() { curl -fsSL --retry 3 -o "$2" "$1"; }
elif command -v wget >/dev/null 2>&1; then
    FETCH=wget
    fetch() { wget -q -O "$2" "$1"; }
else
    err "curl or wget is required"
fi

if command -v sha256sum >/dev/null 2>&1; then
    sha256() { sha256sum "$1" | cut -d' ' -f1; }
elif command -v shasum >/dev/null 2>&1; then
    sha256() { shasum -a 256 "$1" | cut -d' ' -f1; }
else
    err "sha256sum or shasum is required to verify the download"
fi

# --- go ---------------------------------------------------------------------

tmp="$(mktemp -d)"
trap 'cursor_show; rm -rf "$tmp"' EXIT
trap 'exit 130' INT TERM
cursor_hide

printf '\n  %scargo-ws-lsp%s %s· %s · %s%s\n\n' "$C_BOLD" "$C_RESET" "$C_DIM" "$VERSION" "$target" "$C_RESET" >&2

step "Fetching checksum" fetch "$base/$asset.sha256" "$tmp/$asset.sha256"
ok "Fetched checksum"

download "$base/$asset" "$tmp/$asset" "Downloading"
ok "Downloaded $asset ($(human "$(wc -c < "$tmp/$asset" | tr -d ' ')"))"

expected="$(cut -d' ' -f1 < "$tmp/$asset.sha256")"
hash_to() { sha256 "$1" > "$2"; }
step "Verifying checksum" hash_to "$tmp/$asset" "$tmp/actual"
actual="$(cat "$tmp/actual")"
if [ -z "$expected" ] || [ "$expected" != "$actual" ]; then
    err "Checksum mismatch, not installing
      expected ${expected:-<empty>}
      actual   $actual"
fi
ok "Checksum verified ${C_DIM}sha256:$(printf '%s' "$actual" | cut -c1-16)…${C_RESET}"

step "Installing" tar -xzf "$tmp/$asset" -C "$tmp"
[ -f "$tmp/$BIN" ] || err "Archive does not contain $BIN"
mkdir -p "$INSTALL_DIR"
# Copy to a temp name, then rename: a running server is never half-overwritten.
cp "$tmp/$BIN" "$INSTALL_DIR/.$BIN.new"
chmod 755 "$INSTALL_DIR/.$BIN.new"
mv -f "$INSTALL_DIR/.$BIN.new" "$INSTALL_DIR/$BIN"
ok "Installed ${C_BOLD}$INSTALL_DIR/$BIN${C_RESET}"

case ":$PATH:" in
    *":$INSTALL_DIR:"*) ;;
    *) printf '\n  %s!%s %s is not on your PATH. Add it with:\n      export PATH="%s:$PATH"\n' \
        "$C_MAGENTA" "$C_RESET" "$INSTALL_DIR" "$INSTALL_DIR" >&2 ;;
esac
printf '\n' >&2

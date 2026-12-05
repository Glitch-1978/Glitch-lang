#!/bin/sh
# Glitch installer for Linux and macOS.
#
#   curl -fsSL https://raw.githubusercontent.com/Glitch-1978/Glitch-lang/main/install.sh | sh
#
# Environment variables:
#   GLITCH_REPO      GitHub repository (default: Glitch-1978/Glitch-lang)
#   GLITCH_VERSION   Release version/tag, or "latest" (default: latest)
#   GLITCH_PREFIX    Install prefix (default: ~/.local)
#   GLITCH_TARGET    Override target triple
#   GLITCH_FROM      Install from a local tarball or staged directory
set -eu

REPO="${GLITCH_REPO:-Glitch-1978/Glitch-lang}"
VERSION="${GLITCH_VERSION:-latest}"
PREFIX="${GLITCH_PREFIX:-${PREFIX:-$HOME/.local}}"
TARGET="${GLITCH_TARGET:-}"
FROM="${GLITCH_FROM:-}"

say() { printf '%s\n' "$*"; }
err() { printf 'error: %s\n' "$*" >&2; exit 1; }

usage() {
    cat <<'EOF'
Glitch installer (Linux and macOS)

Usage:
  install.sh [options]

Options:
  --prefix DIR       Install prefix (default: ~/.local)
  --version VER      Release version or tag (default: latest)
  --target TRIPLE    Override target triple (e.g. aarch64-apple-darwin)
  --from PATH        Install from a local .tar.gz or staged directory
  --repo OWNER/REPO  GitHub repository to download from
  -h, --help         Show this help

Environment:
  GLITCH_REPO, GLITCH_VERSION, GLITCH_PREFIX, GLITCH_TARGET, GLITCH_FROM

Layout:
  <prefix>/bin/glitch
  <prefix>/lib/glitch/libglitch_rt.a
EOF
}

need_value() {
    [ "$#" -ge 2 ] || err "missing value for $1"
}

while [ "$#" -gt 0 ]; do
    case "$1" in
        --prefix)    need_value "$@"; PREFIX="$2"; shift 2 ;;
        --prefix=*)  PREFIX="${1#*=}"; shift ;;
        --version)   need_value "$@"; VERSION="$2"; shift 2 ;;
        --version=*) VERSION="${1#*=}"; shift ;;
        --target)    need_value "$@"; TARGET="$2"; shift 2 ;;
        --target=*)  TARGET="${1#*=}"; shift ;;
        --from)      need_value "$@"; FROM="$2"; shift 2 ;;
        --from=*)    FROM="${1#*=}"; shift ;;
        --repo)      need_value "$@"; REPO="$2"; shift 2 ;;
        --repo=*)    REPO="${1#*=}"; shift ;;
        -h|--help)   usage; exit 0 ;;
        *)           err "unknown option: $1 (try --help)" ;;
    esac
done

detect_target() {
    os=$(uname -s 2>/dev/null || true)
    arch=$(uname -m 2>/dev/null || true)
    case "$arch" in
        x86_64|amd64) arch=x86_64 ;;
        arm64|aarch64) arch=aarch64 ;;
        *) err "unsupported architecture: $arch" ;;
    esac
    case "$os" in
        Linux)  echo "$arch-unknown-linux-gnu" ;;
        Darwin) echo "$arch-apple-darwin" ;;
        *) err "unsupported OS: $os (on Windows use install-windows.ps1)" ;;
    esac
}

[ -n "$TARGET" ] || TARGET=$(detect_target)
case "$VERSION" in v*) VERSION="${VERSION#v}" ;; esac

tmp=$(mktemp -d 2>/dev/null || mktemp -d -t glitch)
trap 'rm -rf "$tmp"' EXIT INT TERM

src=""
if [ -n "$FROM" ]; then
    [ -e "$FROM" ] || err "not found: $FROM"
    if [ -d "$FROM" ]; then
        src="$FROM"
    else
        case "$FROM" in
            *.tar.gz|*.tgz) tar -xzf "$FROM" -C "$tmp" ;;
            *.zip) err "zip archives are for Windows; download the .tar.gz release on this platform" ;;
            *) err "unsupported archive: $FROM" ;;
        esac
        src="$tmp"
    fi
else
    if [ "$VERSION" = "latest" ]; then
        url="https://github.com/$REPO/releases/latest/download/glitch-$TARGET.tar.gz"
    else
        url="https://github.com/$REPO/releases/download/v$VERSION/glitch-$TARGET.tar.gz"
    fi
    archive="$tmp/glitch.tar.gz"
    say "Downloading $url"
    if command -v curl >/dev/null 2>&1; then
        curl -fL --retry 3 --retry-delay 2 -o "$archive" "$url"
    elif command -v wget >/dev/null 2>&1; then
        wget -O "$archive" "$url"
    else
        err "curl or wget is required to download a release"
    fi
    tar -xzf "$archive" -C "$tmp"
    src="$tmp"
fi

find_bin() {
    if [ -f "$src/bin/glitch" ]; then
        printf '%s\n' "$src/bin/glitch"
        return
    fi
    find "$src" -type f -name glitch 2>/dev/null | head -n 1
}

find_rt() {
    for candidate in \
        "$src/lib/glitch/libglitch_rt.a" \
        "$src/lib/libglitch_rt.a" \
        "$src/lib/glitch/glitch_rt.lib" \
        "$src/lib/glitch_rt.lib"
    do
        if [ -f "$candidate" ]; then
            printf '%s\n' "$candidate"
            return
        fi
    done
    find "$src" -type f \( -name 'libglitch_rt.a' -o -name 'glitch_rt.lib' \) 2>/dev/null | head -n 1
}

bin=$(find_bin)
[ -n "$bin" ] || err "could not find the glitch binary in the package"
rt=$(find_rt)
[ -n "$rt" ] || err "could not find libglitch_rt.a in the package"

mkdir -p "$PREFIX/bin" "$PREFIX/lib/glitch"
cp "$bin" "$PREFIX/bin/glitch.tmp.$$"
chmod 0755 "$PREFIX/bin/glitch.tmp.$$"
mv "$PREFIX/bin/glitch.tmp.$$" "$PREFIX/bin/glitch"

rt_name=$(basename "$rt")
cp "$rt" "$PREFIX/lib/glitch/$rt_name.tmp.$$"
chmod 0644 "$PREFIX/lib/glitch/$rt_name.tmp.$$"
mv "$PREFIX/lib/glitch/$rt_name.tmp.$$" "$PREFIX/lib/glitch/$rt_name"

say "Installed glitch to $PREFIX/bin/glitch"
say "Installed runtime to $PREFIX/lib/glitch/$rt_name"
if ! "$PREFIX/bin/glitch" --version 2>/dev/null; then
    say "warning: the installed compiler could not start."
    say "It needs the LLVM 23.1 shared runtime; see docs/install.md troubleshooting."
fi

case ":$PATH:" in
    *":$PREFIX/bin:"*) ;;
    *)
        say ""
        say "Add Glitch to your PATH, for example:"
        say "  export PATH=\"$PREFIX/bin:\$PATH\""
        say ""
        say "Then restart your shell or run the line above."
        ;;
esac

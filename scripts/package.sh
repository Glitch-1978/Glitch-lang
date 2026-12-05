#!/usr/bin/env bash
# Build a release archive for the host (or a specified) target.
#
#   scripts/package.sh
#   scripts/package.sh --target aarch64-unknown-linux-gnu
#
# Output:
#   dist/glitch-<target>.tar.gz
#   dist/glitch-<target>.tar.gz.sha256
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

TARGET="$(rustc -vV | sed -n 's/^host: //p')"
OUT="$ROOT/dist"

while [ "$#" -gt 0 ]; do
    case "$1" in
        --target) [ "$#" -ge 2 ] || { echo "missing value for --target" >&2; exit 1; }; TARGET="$2"; shift 2 ;;
        --target=*) TARGET="${1#*=}"; shift ;;
        --out) [ "$#" -ge 2 ] || { echo "missing value for --out" >&2; exit 1; }; OUT="$2"; shift 2 ;;
        --out=*) OUT="${1#*=}"; shift ;;
        -h|--help)
            sed -n '2,12p' "$0"
            exit 0
            ;;
        *) echo "unknown option: $1" >&2; exit 1 ;;
    esac
done

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)"
[ -n "$VERSION" ] || { echo "could not read workspace version from Cargo.toml" >&2; exit 1; }

echo "Building Glitch $VERSION for $TARGET"
cargo build --release --target "$TARGET" -p glitch_cli -p glitch_rt

LIBDIR="target/$TARGET/release"
BIN="$LIBDIR/glitch"
RT="$LIBDIR/libglitch_rt.a"

[ -f "$BIN" ] || { echo "missing binary: $BIN" >&2; exit 1; }
[ -f "$RT" ] || { echo "missing runtime library: $RT" >&2; exit 1; }

STAGE="$OUT/glitch-$TARGET"
rm -rf "$STAGE"
mkdir -p "$STAGE/bin" "$STAGE/lib/glitch" "$STAGE/docs"
cp "$BIN" "$STAGE/bin/glitch"
cp "$RT" "$STAGE/lib/glitch/libglitch_rt.a"
cp LICENSE README.md CHANGELOG.md "$STAGE/"
cp docs/*.md "$STAGE/docs/"

ARCHIVE="$OUT/glitch-$TARGET.tar.gz"
rm -f "$ARCHIVE" "$ARCHIVE.sha256"
tar -C "$STAGE" -czf "$ARCHIVE" bin lib docs LICENSE README.md CHANGELOG.md

if command -v sha256sum >/dev/null 2>&1; then
    (cd "$OUT" && sha256sum "glitch-$TARGET.tar.gz" > "glitch-$TARGET.tar.gz.sha256")
else
    (cd "$OUT" && shasum -a 256 "glitch-$TARGET.tar.gz" > "glitch-$TARGET.tar.gz.sha256")
fi

rm -rf "$STAGE"
echo "wrote $ARCHIVE"
echo "wrote $ARCHIVE.sha256"

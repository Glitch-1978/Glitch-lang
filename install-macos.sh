#!/usr/bin/env bash
# macOS-only convenience wrapper around install.sh.
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
arch=$(uname -m)
case "$arch" in
    x86_64|amd64) target=x86_64-apple-darwin ;;
    arm64|aarch64) target=aarch64-apple-darwin ;;
    *) echo "error: unsupported macOS architecture: $arch" >&2; exit 1 ;;
esac
exec "$here/install.sh" --target "$target" "$@"

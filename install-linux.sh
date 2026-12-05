#!/usr/bin/env bash
# Linux-only convenience wrapper around install.sh.
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
arch=$(uname -m)
case "$arch" in
    x86_64|amd64) target=x86_64-unknown-linux-gnu ;;
    aarch64|arm64) target=aarch64-unknown-linux-gnu ;;
    *) echo "error: unsupported Linux architecture: $arch" >&2; exit 1 ;;
esac
exec "$here/install.sh" --target "$target" "$@"

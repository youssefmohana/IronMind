#!/bin/bash
# Manage a IronMind disk image while IronMind is not running, for example:
#   ./disk.sh disk.img put model.bin /models/model.bin
set -euo pipefail
here="$(dirname "$(realpath "$0")")"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/.cache/rustos-target}"
exec cargo run -q --release --manifest-path "$here/Cargo.toml" -p fs --example disk -- "$@"

#!/bin/sh
# Local development with sibling checkouts. Does not replace either installed CLI.
set -eu
export CARGO_PROFILE_DEV_DEBUG="${CARGO_PROFILE_DEV_DEBUG:-0}"
root=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd -P)
rook_root="$root/../rook"
export CARGO_TARGET_DIR="$rook_root/target"
(cd "$rook_root" && cargo build -p rook-cli -p rookd --bins)
export RTERM_ROOK="$CARGO_TARGET_DIR/debug/rook"
export CARGO_TARGET_DIR="$root/target"
(cd "$root" && cargo build -p rterm-app)
exec "$CARGO_TARGET_DIR/debug/rterm" "$@"

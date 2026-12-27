#!/usr/bin/env bash
# Check the code, and compare each screen of the window with its approved picture.
#
# run.sh PICTURES [approve]
set -euo pipefail
cd "$(dirname "$0")/../.."
HALFOP_LOOK_OUTPUT=$(mkdir -p "$1" && cd "$1" && pwd)
export HALFOP_LOOK_OUTPUT HALFOP_LOOK=${2:-}
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked --no-fail-fast
GDK_BACKEND=x11 GSK_RENDERER=cairo xvfb-run --auto-servernum --server-args='-screen 0 1300x900x24' \
  cargo test --package halfop-window --bin halfop --test crash --locked -- --ignored
cargo test --package halfop-window --test look --locked -- --ignored

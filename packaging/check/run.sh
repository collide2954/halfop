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
cargo test --workspace --test keyring --locked -- --ignored
GDK_BACKEND=x11 GSK_RENDERER=cairo xvfb-run --auto-servernum --server-args='-screen 0 1300x900x24' \
  cargo test --workspace --bin halfop --test crash --locked -- --ignored
# Three programs share the pictures, because most of the time passes with waiting for a window.
pids=()
for part in 0/3 1/3 2/3; do
  HALFOP_PART=$part cargo test --workspace --test look --locked -- --ignored &
  pids+=("$!")
done
is_good=true
for pid in "${pids[@]}"; do
  wait "$pid" || is_good=false
done
"$is_good"

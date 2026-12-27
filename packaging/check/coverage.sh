#!/usr/bin/env bash
# Run all tests, and fail if they reach too few lines of the code.
#
# coverage.sh PERCENT
set -euo pipefail
cd "$(dirname "$0")/../.."
folder=$(mktemp -d)
trap 'rm -rf "$folder"' EXIT
export CARGO_TARGET_DIR=${COVERAGE_TARGET:-$PWD/target/coverage}
export RUSTC_WORKSPACE_WRAPPER=$PWD/packaging/check/instrument
export HALFOP_LOOK_OUTPUT=$folder/pictures
mkdir "$HALFOP_LOOK_OUTPUT"
# Some tests kill the program, so it writes the numbers while it runs.
export LLVM_PROFILE_FILE="$folder/%c%p-%m.profraw"
# The job for the code says which test failed. Here, only the reached lines count.
cargo test --workspace --locked --no-fail-fast || true
cargo test --workspace --test keyring --locked -- --ignored || true
GDK_BACKEND=x11 GSK_RENDERER=cairo xvfb-run --auto-servernum --server-args='-screen 0 1300x900x24' \
  cargo test --workspace --bin halfop --test crash --locked -- --ignored || true
for part in 0/3 1/3 2/3; do
  HALFOP_PART=$part cargo test --workspace --test look --locked -- --ignored >/dev/null 2>&1 &
done
wait
llvm-profdata merge --sparse --output "$folder/all.profdata" "$folder"/*.profraw
programs=()
while IFS= read -r program; do
  programs+=(--object "$program")
done < <(cargo test --workspace --locked --no-run --message-format=json 2>/dev/null |
  python3 -I -c 'import json, sys
for line in sys.stdin:
    path = json.loads(line).get("executable")
    if path: print(path)')
llvm-cov export --format=lcov --instr-profile "$folder/all.profdata" "${programs[@]}" >"$folder/lines"
packaging/check/coverage.py "$folder/lines" "$1"

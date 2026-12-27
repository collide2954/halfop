#!/usr/bin/env bash
# Change the new code in small ways, one at a time, and fail if no test notices it.
#
# mutants.sh CHANGE PART
#
# CHANGE is a file with the difference to the last checked state. PART is a part of the work, such as 0/4.
set -euo pipefail
cd "$(dirname "$0")/../.."
if ! grep -q '^+++ b/crates/.*/src/' "$1"; then
  echo "The change has no code."
  exit 0
fi
# A change after which the tests never end is noticed too, and has the status 3.
cargo mutants --in-diff "$1" --shard "$2" --in-place --no-shuffle --output /tmp/mutants || [ $? = 3 ]

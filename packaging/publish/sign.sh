#!/usr/bin/env bash
# Sign new packages in their folder. SIGNING_KEY has the private key.
#
# sign.sh PACKAGES
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
. "$root/packaging/publish/key.sh"
rpm --import "$root/packaging/halfop.asc"
for package in "$1"/*.rpm; do
  rpmsign --define "_openpgp_sign_id $fingerprint" --define "_openpgp_sign gpg" --addsign "$package" >/dev/null
  rpmkeys --checksig --verbose "$package" | grep -qi "signature.*OK" || { echo "$package has no signature." >&2; exit 1; }
  echo "signed ${package##*/}"
done

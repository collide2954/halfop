# Read the private key from SIGNING_KEY into a folder in memory, and set `fingerprint`. The other scripts load this one.
GNUPGHOME=$(mktemp -d /dev/shm/halfop-key.XXXXXX)
export GNUPGHOME
trap 'gpgconf --kill all 2>/dev/null || true; rm -rf "$GNUPGHOME"' EXIT
gpg --batch --quiet --import <<<"${SIGNING_KEY:?There is no key}"
unset SIGNING_KEY
fingerprint=$(gpg --batch --with-colons --list-secret-keys | awk -F: '$1 == "fpr" { print $10; exit }')
# The packages must have the key that people get from the repository.
gpg --batch --with-colons --show-keys "$root/packaging/halfop.asc" | grep -q "^fpr:.*:$fingerprint:" || {
  echo "The secret on GitHub is not the key in packaging/halfop.asc." >&2
  exit 1
}

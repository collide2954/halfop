#!/usr/bin/env bash
# Create the key that signs the packages, or extend it by two years if the backup exists.
#
# signing-key.sh [BACKUP]
#
# The private key goes to two places: the secrets of the repository on GitHub, where only a workflow can use it, and
# BACKUP, which a password protects. The public key goes to packaging/halfop.asc. Nothing else keeps the private key.
set -euo pipefail
umask 077
ulimit -c 0
repository=collide2954/halfop
secret=SIGNING_KEY
backup=${1:-$HOME/halfop-signing-key.gpg}
public=$(cd "$(dirname "$0")" && pwd)/halfop.asc

die() { echo "$*" >&2; exit 1; }
[ -t 0 ] || die "Run this script in a terminal, because it asks for a password."
for tool in gh gpg; do
  command -v "$tool" >/dev/null || die "$tool is missing."
done
gh auth status --hostname github.com >/dev/null 2>&1 || die "gh is not logged in. Run: gh auth login"

# This folder is in memory, and it is gone when the script ends.
[ -d "${XDG_RUNTIME_DIR:-}" ] || die "XDG_RUNTIME_DIR is missing."
GNUPGHOME=$(mktemp -d "$XDG_RUNTIME_DIR/halfop-key.XXXXXX")
export GNUPGHOME
trap 'gpgconf --kill all 2>/dev/null || true; rm -rf "$GNUPGHOME"' EXIT
gpg=(gpg --batch --quiet --no-tty --pinentry-mode loopback)

if [ -e "$backup" ]; then
  echo "$backup exists, so this extends its key by two years."
  IFS= read -rsp "Password of the backup: " password; echo
  "${gpg[@]}" --passphrase-fd 3 --decrypt "$backup" 3<<<"$password" | "${gpg[@]}" --import ||
    die "The password is wrong, or the backup is damaged. Nothing was changed."
else
  if gh secret list --repo "$repository" --json name --jq '.[].name' | grep -qx "$secret"; then
    die "GitHub already has a key, and $backup is missing. Give the path of the backup."
  fi
  echo "This creates the key that signs the packages of Halfop."
  echo "Choose a password for the backup, with at least 12 characters, and keep it in your password manager."
  IFS= read -rsp "Password: " password; echo
  [ "${#password}" -ge 12 ] || die "The password is too short. Nothing was changed."
  IFS= read -rsp "The same password again: " again; echo
  [ "$password" = "$again" ] || die "The passwords differ. Nothing was changed."
  "${gpg[@]}" --passphrase '' --quick-generate-key "Halfop packages" rsa4096 sign 2y
fi

fingerprint=$("${gpg[@]}" --with-colons --list-secret-keys | awk -F: '$1 == "fpr" { print $10; exit }')
[ -n "$fingerprint" ] || die "There is no key. Nothing was changed."
"${gpg[@]}" --quick-set-expire "$fingerprint" 2y

# The backup comes first, because GitHub never shows a secret again.
"${gpg[@]}" --armor --export-secret-keys "$fingerprint" |
  "${gpg[@]}" --passphrase-fd 3 --symmetric --cipher-algo AES256 --output "$GNUPGHOME/backup" 3<<<"$password"
"${gpg[@]}" --passphrase-fd 3 --decrypt "$GNUPGHOME/backup" 3<<<"$password" |
  "${gpg[@]}" --with-colons --show-keys | grep -q "^fpr:.*:$fingerprint:" || die "The backup cannot be read again."
cp "$GNUPGHOME/backup" "$backup.new"
mv "$backup.new" "$backup"

"${gpg[@]}" --armor --export-secret-keys "$fingerprint" | gh secret set "$secret" --repo "$repository"
"${gpg[@]}" --armor --export "$fingerprint" >"$public"
chmod 644 "$public"

echo
echo "Done. GitHub can sign packages now."
echo "Fingerprint: $fingerprint"
echo "Backup:      $backup (move it to a safe place, and keep its password)"
echo "Public key:  $public"

#!/usr/bin/env bash
# Install the package on a system, use it there, and remove it again.
#
# run.sh IMAGE PACKAGE OUT
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
image=$1 package=$2 out=$(mkdir -p "$3" && cd "$3" && pwd)
chmod 777 "$out"
context=$(mktemp -d)
name=halfop-test-$$
trap 'podman rm --force --time 0 "$name" >/dev/null 2>&1 || true; rm -rf "$context"' EXIT
mkdir "$context/packages"
cp "$package" "$context/packages/halfop.rpm"
cp "$here/session.py" "$here/contacts.py" "$context"
podman build --quiet --build-arg "SYSTEM=$image" --tag "$name" --file "$here/Containerfile" "$context"

# Without a network, a mistake in the test cannot reach a real IRC server. `contacts.py` needs the right.
podman run --detach --network none --cap-add NET_ADMIN --name "$name" --systemd=always \
  --security-opt label=disable --volume "$out:/out" "$name" >/dev/null
for _ in $(seq 60); do
  podman exec "$name" test -S /run/user/1000/bus 2>/dev/null && break
  sleep 1
done
if ! podman exec "$name" test -S /run/user/1000/bus; then
  echo "FAIL  the session does not start"
  podman exec "$name" journalctl --no-pager --unit systemd-logind --unit "user@1000" --lines 40 || true
  exit 1
fi
podman exec --detach "$name" sh -c 'exec python3 /usr/local/lib/contacts.py >/out/contacts.log 2>&1'
session=(--user ada --workdir /tmp --env HOME=/home/ada --env LANG=C.UTF-8 --env XDG_RUNTIME_DIR=/run/user/1000
  --env DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus)
if ! podman exec "${session[@]}" "$name" python3 /usr/local/lib/session.py /out; then
  podman exec "${session[@]}" "$name" sh -c 'cat ~/.config/halfop/*.toml' || true
  podman exec "${session[@]}" "$name" journalctl --user --no-pager --lines 60 || true
  exit 1
fi

podman exec "$name" sh -c '
  if command -v rpm-ostree >/dev/null; then rpm-ostree uninstall halfop; else dnf remove -y halfop; fi >/dev/null
  ! find /usr /etc -name "*halfop*" -not -name "halfop-test*" | grep .'
echo "ok    the package leaves nothing behind"
podman rmi "$name" >/dev/null 2>&1 || true

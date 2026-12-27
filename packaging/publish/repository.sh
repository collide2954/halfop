#!/usr/bin/env bash
# Build the files of the repository from the signed packages of the last releases.
#
# repository.sh PACKAGES OUT ADDRESS
#
# PACKAGES has a folder for each version of Fedora, such as `45`, and ADDRESS is the web address of OUT.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
packages=$(cd "$1" && pwd) out=$(mkdir -p "$2" && cd "$2" && pwd) address=$3
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
rpm --import "$root/packaging/halfop.asc"
cp "$root/packaging/halfop.asc" "$out/halfop.asc"
sed "s#@ADDRESS@#$address#" "$root/packaging/publish/halfop.repo" >"$out/halfop.repo"
for folder in "$packages"/*/; do
  version=$(basename "$folder")
  target=$out/fedora/$version/x86_64
  mkdir -p "$target"
  cp "$folder"/*.x86_64.rpm "$target"
  for package in "$target"/*.rpm; do
    rpmkeys --define "_pkgverify_level signature" --checksig "$package" >/dev/null || {
      echo "$package has no valid signature." >&2
      exit 1
    }
  done
  createrepo_c --quiet "$target"

  # The description of the app, which GNOME Software shows before the installation. The newest package has it.
  newest=$(printf '%s\n' "$target"/*.rpm | sort -V | tail -1)
  rm -rf "$work"/*
  mkdir "$work/root" "$work/data"
  (cd "$work/root" && rpm2cpio "$newest" | cpio --quiet -idm)
  appstreamcli compose --origin halfop --result-root "$work/data" --data-dir "$work/data" --icons-dir "$work/data/icons" \
    --media-dir "$out/media/$version" --media-baseurl "$address/media/$version" --components io.github.collide2954.Halfop \
    "$work/root" >"$work/log" || { cat "$work/log"; exit 1; }
  # `dnf` reads both only with these names and as `gz`.
  gunzip --stdout "$work/data/halfop.xml.gz" >"$work/data/appstream.xml"
  tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner -C "$work/data/icons" -cf "$work/data/appstream-icons.tar" .
  modifyrepo_c --compress-type gz --mdtype appstream "$work/data/appstream.xml" "$target/repodata" >/dev/null
  modifyrepo_c --compress-type gz --mdtype appstream-icons "$work/data/appstream-icons.tar" "$target/repodata" >/dev/null
  echo "Fedora $version has $(find "$target" -name '*.rpm' | wc -l) packages."
done

#!/usr/bin/env bash
# A buildable snap folder for one release's .deb:
#   packaging/snap/render.sh VERSION DEB OUT
# then `cd OUT && snapcraft pack`.
set -euo pipefail
ver=$1 deb=$(cd "$(dirname "$2")" && pwd)/$(basename "$2") out=$3
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
rm -rf "$out" && mkdir -p "$out/snap/gui" "$out/launcher"
sed -e "s#@VERSION@#$ver#" -e "s#@DEB@#$deb#" "$here/snapcraft.yaml.in" > "$out/snap/snapcraft.yaml"
cp "$here/launcher/shapecraft-launch" "$out/launcher/"
chmod 755 "$out/launcher/shapecraft-launch"
cp "$root/assets/icon/png/shapecraft-256.png" "$out/snap/gui/shapecraft.png"

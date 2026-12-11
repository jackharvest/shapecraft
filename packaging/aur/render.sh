#!/usr/bin/env bash
# The AUR's PKGBUILD for one release, on stdout.
#   packaging/aur/render.sh v0.14.2-alpha DEB_SHA256
# pkgver is the version without its tag suffix (0.14.2), the number the release's file names carry.
set -euo pipefail
tag=$1 sha=$2
ver=${tag#v}
ver=${ver%%-*}
[[ $ver =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "can't read a version from $tag" >&2; exit 1; }
[[ $sha =~ ^[0-9a-f]{64}$ ]] || { echo "not a sha256: $sha" >&2; exit 1; }
sed -e "s/@PKGVER@/$ver/" -e "s/@TAG@/$tag/" -e "s/@SHA256@/$sha/" "$(dirname "$0")/PKGBUILD.in"

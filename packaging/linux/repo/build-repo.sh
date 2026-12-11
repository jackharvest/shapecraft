#!/usr/bin/env bash
# ShapeCraft's apt and dnf/zypper repositories, built from one release's .deb and .rpm into a static folder that
# GitHub Pages serves (https://jackharvest.github.io/shapecraft/). Only the newest version is kept: older ones stay
# on the GitHub releases page.
#
#   packaging/linux/repo/build-repo.sh DIST OUT KEYID
#
# DIST holds shapecraft-*-linux-*.deb and .rpm. KEYID is a secret key already in gpg's keyring (the release job
# imports PACKAGES_GPG_PRIVATE_KEY; packages.yml makes a throwaway one). Needs apt-ftparchive (apt-utils),
# createrepo_c, rpmsign (rpm) and gpg.
#
# Layout:
#   shapecraft.asc                      the public key (apt's signed-by, dnf/zypper's gpgkey)
#   deb/dists/stable/{InRelease,Release,Release.gpg}, deb/dists/stable/main/binary-amd64/Packages(.gz)
#   deb/pool/main/shapecraft_<version>_amd64.deb
#   rpm/shapecraft-<version>-1.x86_64.rpm (signed), rpm/repodata/ (repomd.xml signed: repomd.xml.asc)
#   shapecraft.sources, shapecraft.repo  what the one-liners in packaging/linux/repo/README.md download
#   index.html                          those one-liners, for people who open the address in a browser
set -euo pipefail
dist=$1 out=$2 key=$3
here=$(cd "$(dirname "$0")" && pwd)
base=${REPO_URL:-https://jackharvest.github.io/shapecraft}

shopt -s nullglob
debs=("$dist"/shapecraft-*-linux-*.deb)
rpms=("$dist"/shapecraft-*-linux-*.rpm)
shopt -u nullglob
[ ${#debs[@]} -ge 1 ] && [ ${#rpms[@]} -ge 1 ] || { echo "no .deb/.rpm in $dist" >&2; exit 1; }

rm -rf "$out" && mkdir -p "$out/deb/pool/main" "$out/deb/dists/stable/main/binary-amd64" "$out/rpm"
gpg --batch --armor --export "$key" > "$out/shapecraft.asc"

# apt: a normal (not flat) repository, so `apt` shows the suite and component like any other.
for d in "${debs[@]}"; do
  ver=$(dpkg-deb -f "$d" Version) arch=$(dpkg-deb -f "$d" Architecture)
  cp "$d" "$out/deb/pool/main/shapecraft_${ver}_${arch}.deb"
done
(
  cd "$out/deb"
  apt-ftparchive packages pool > dists/stable/main/binary-amd64/Packages
  gzip -9nk dists/stable/main/binary-amd64/Packages
  apt-ftparchive \
    -o APT::FTPArchive::Release::Origin=ShapeCraft -o APT::FTPArchive::Release::Label=ShapeCraft \
    -o APT::FTPArchive::Release::Suite=stable -o APT::FTPArchive::Release::Codename=stable \
    -o APT::FTPArchive::Release::Architectures=amd64 -o APT::FTPArchive::Release::Components=main \
    -o APT::FTPArchive::Release::Description="ShapeCraft, local-first direct-modeling CAD" \
    release dists/stable > dists/stable/Release
  gpg --batch --yes --local-user "$key" --clearsign -o dists/stable/InRelease dists/stable/Release
  gpg --batch --yes --local-user "$key" --armor --detach-sign -o dists/stable/Release.gpg dists/stable/Release
)

# dnf and zypper: each package signed, and the metadata too.
for r in "${rpms[@]}"; do
  name=$(rpm -qp --qf '%{NAME}-%{VERSION}-%{RELEASE}.%{ARCH}.rpm' "$r" 2>/dev/null)
  cp "$r" "$out/rpm/$name"
  rpmsign --define "_gpg_name $key" --define "_openpgp_sign_id $key" --addsign "$out/rpm/$name" > /dev/null
done
createrepo_c --quiet --simple-md-filenames "$out/rpm"
gpg --batch --yes --local-user "$key" --armor --detach-sign -o "$out/rpm/repodata/repomd.xml.asc" "$out/rpm/repodata/repomd.xml"

sed "s#@BASE@#$base#g" "$here/shapecraft.sources.in" > "$out/shapecraft.sources"
sed "s#@BASE@#$base#g" "$here/shapecraft.repo.in" > "$out/shapecraft.repo"
sed "s#@BASE@#$base#g" "$here/index.html.in" > "$out/index.html"
touch "$out/.nojekyll"
find "$out" -type f | sort

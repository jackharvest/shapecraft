#!/usr/bin/env bash
# One-time setup for the Linux package managers (docs/linux-packages.md). Run it yourself, once, on your own machine,
# signed in to gh as the repository owner. It never prints a private key; `repos` leaves one backup file for you to store.
#
#   bash packaging/linux/setup-publishing.sh repos     signing key for the apt/dnf/zypper repositories + GitHub Pages
#   bash packaging/linux/setup-publishing.sh aur       ssh key for the AUR (then paste the public key into your AUR account)
#   bash packaging/linux/setup-publishing.sh snap      Snap Store name + upload credentials (opens a browser to sign in)
#
# Each step is safe to skip: release.yml's job for it then just says it wasn't published.
set -euo pipefail
repo=jackharvest/shapecraft
here=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

case "${1:-}" in
  repos)
    export GNUPGHOME="$tmp/gnupg" && mkdir -m 700 "$GNUPGHOME"
    # RSA, not Ed25519: openSUSE Leap's rpm can't check EdDSA signatures.
    gpg --batch --pinentry-mode loopback --passphrase '' \
      --quick-gen-key 'ShapeCraft packages <shapecraft-packages@users.noreply.github.com>' rsa4096 sign 5y
    fpr=$(gpg --list-secret-keys --with-colons | awk -F: '/^fpr/ {print $10; exit}')
    gpg --batch --armor --export-secret-keys "$fpr" | gh secret set PACKAGES_GPG_PRIVATE_KEY -R "$repo"
    gpg --batch --armor --export "$fpr" > "$here/repo/shapecraft.asc"
    # A copy to keep somewhere safe (a password manager): renewing the key later needs it.
    backup="$HOME/shapecraft-packages-signing-key.asc"
    (umask 077 && gpg --batch --armor --export-secret-keys "$fpr" > "$backup")
    # Pages from GitHub Actions (release.yml's linux-repos job deploys it).
    gh api -X POST "repos/$repo/pages" -f build_type=workflow > /dev/null 2>&1 \
      || gh api -X PUT "repos/$repo/pages" -f build_type=workflow > /dev/null
    echo "Done. Key $fpr is the PACKAGES_GPG_PRIVATE_KEY secret; its public half is in packaging/linux/repo/shapecraft.asc"
    echo "(commit that file). A copy of the private key is in $backup: move it into your password manager and delete it."
    echo "It expires in 5 years; extend it then (gpg --import it, gpg --quick-set-expire), don't make a new one."
    ;;
  aur)
    ssh-keygen -q -t ed25519 -N '' -C 'shapecraft releases -> AUR' -f "$tmp/aur"
    gh secret set AUR_SSH_PRIVATE_KEY -R "$repo" < "$tmp/aur"
    echo "Done: AUR_SSH_PRIVATE_KEY is set. Now sign in at https://aur.archlinux.org (make an account if needed),"
    echo "My Account ▸ SSH Public Key, and paste this line:"
    echo
    cat "$tmp/aur.pub"
    echo
    echo "The next release creates the shapecraft-bin package under your account."
    ;;
  snap)
    command -v snapcraft > /dev/null || { echo "Install snapcraft first: sudo snap install snapcraft --classic"; exit 1; }
    snapcraft login
    snapcraft register shapecraft
    snapcraft export-login --snaps=shapecraft --acls=package_access,package_push,package_update,package_release \
      --channels=beta,edge "$tmp/snap.login"
    gh secret set SNAPCRAFT_STORE_CREDENTIALS -R "$repo" < "$tmp/snap.login"
    echo "Done: the shapecraft name is yours and SNAPCRAFT_STORE_CREDENTIALS is set (it expires in a year)."
    ;;
  *)
    sed -n '2,10p' "$0"
    exit 1
    ;;
esac

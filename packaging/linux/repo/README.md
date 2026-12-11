# Installing ShapeCraft with your package manager (Linux)

> **Not live yet.** These channels open with an upcoming release; until then, use the downloads on the
> [releases page](https://github.com/jackharvest/shapecraft/releases).

ShapeCraft has its own apt and dnf/zypper repositories, so it updates with the rest of your system. On Arch and
its relatives (CachyOS, EndeavourOS, Manjaro) it's in the AUR as `shapecraft-bin`. The AppImage, .deb, .rpm and
tar.gz stay on the [releases page](https://github.com/jackharvest/shapecraft/releases) as before.

A copy installed this way leaves updating to the package manager: ShapeCraft still tells you when a new version is
out, then `apt upgrade` (or `dnf upgrade`, `zypper update`, your AUR helper) installs it.

## Debian, Ubuntu, Linux Mint, Pop!_OS (apt)

```sh
sudo install -d -m 0755 /etc/apt/keyrings
curl -fsSL https://jackharvest.github.io/shapecraft/shapecraft.asc | sudo tee /etc/apt/keyrings/shapecraft.asc > /dev/null
curl -fsSL https://jackharvest.github.io/shapecraft/shapecraft.sources | sudo tee /etc/apt/sources.list.d/shapecraft.sources > /dev/null
sudo apt update && sudo apt install shapecraft
```

## Fedora (dnf)

```sh
sudo curl -fsSLo /etc/yum.repos.d/shapecraft.repo https://jackharvest.github.io/shapecraft/shapecraft.repo
sudo dnf install shapecraft
```

## openSUSE (zypper)

```sh
sudo zypper addrepo https://jackharvest.github.io/shapecraft/shapecraft.repo
sudo zypper install shapecraft
```

## Arch, CachyOS, EndeavourOS, Manjaro (AUR)

```sh
yay -S shapecraft-bin      # or paru -S shapecraft-bin
```

## Ubuntu and others (Snap)

```sh
sudo snap install shapecraft --beta
```

## Removing it

`sudo apt remove shapecraft` (and delete `/etc/apt/sources.list.d/shapecraft.sources` and
`/etc/apt/keyrings/shapecraft.asc`), `sudo dnf remove shapecraft` (and `/etc/yum.repos.d/shapecraft.repo`),
`sudo zypper removerepo shapecraft`, `yay -R shapecraft-bin`, `sudo snap remove shapecraft`. Your projects stay
where they are.

## For maintainers

The release workflow builds all of this from each release's .deb and .rpm (`build-repo.sh`), signs it with the key in
the `PACKAGES_GPG_PRIVATE_KEY` secret and publishes it on GitHub Pages. The AUR package (`packaging/aur`) and the snap
(`packaging/snap`) are pushed by the same workflow. `packages.yml` installs each of them in a clean container of
every distribution above. The checklist and the decisions behind it: docs/linux-packages.md.

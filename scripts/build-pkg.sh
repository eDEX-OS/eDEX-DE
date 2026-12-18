#!/usr/bin/env bash
# Build the Arch package from the current tree (no network fetch of the source tarball).
# Run as a normal user inside an Arch environment: scripts/build-pkg.sh
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
V=$(grep -m1 '^version' "$ROOT/Cargo.toml" | cut -d'"' -f2)
# pkgver cannot contain hyphens: 4.0.0-beta.1 becomes 4.0.0_beta.1.
V=${V//-/_}
cd "$ROOT/packaging/aur"
rm -rf src pkg "edex-de-$V.tar.gz"
git -C "$ROOT" archive --format=tar.gz --prefix="eDEX-DE-$V/" HEAD > "edex-de-$V.tar.gz"
sed -e "s/^pkgver=.*/pkgver=$V/" -e "s|^source=.*|source=(\"edex-de-$V.tar.gz\")|" PKGBUILD > PKGBUILD.local
# shellcheck disable=SC2046,SC2154
sudo pacman -S --needed --noconfirm --asdeps $(source PKGBUILD.local; echo "${makedepends[@]}") >/dev/null
makepkg -p PKGBUILD.local --syncdeps --noconfirm --skipchecksums -f
rm -f PKGBUILD.local
ls -1 "${PKGDEST:-.}"/*.pkg.tar.zst

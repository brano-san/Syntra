#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
target=${CARGO_TARGET_DIR:-"$PWD/target"}
binary="$target/dist/syntra"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ && $(dpkg --print-architecture) == amd64 ]]
[[ $("$binary" --version) == "Syntra $version" ]]
LC_ALL=C readelf -h "$binary" | grep -q 'Machine:.*X86-64'
output="$target/packages/syntra_${version}_amd64.deb"
mkdir -p "$target/packages"
temp=$(mktemp -d)
trap 'rm -rf -- "$temp"' EXIT
stage="$temp/root"
PREFIX=/usr DESTDIR="$stage" sh scripts/install-linux.sh "$binary"
desktop-file-validate "$stage/usr/share/applications/syntra.desktop"
install -Dm644 LICENSE "$stage/usr/share/doc/syntra/copyright"
install -m644 README.md THIRD-PARTY.md "$stage/usr/share/doc/syntra/"
mkdir -p "$stage/DEBIAN" "$temp/debian"
printf 'Source: syntra\n\nPackage: syntra\nArchitecture: amd64\n' > "$temp/debian/control"
libs=$(cd "$temp" && dpkg-shlibdeps -O -e"$stage/usr/bin/syntra")
[[ $libs == shlibs:Depends=*libc6* ]]
cat > "$stage/DEBIAN/control" <<EOF
Package: syntra
Version: $version
Section: devel
Priority: optional
Architecture: amd64
Maintainer: Syntra <brano-san@users.noreply.github.com>
Homepage: https://github.com/brano-san/syntra
Installed-Size: $(du -sk "$stage/usr" | cut -f1)
Depends: ${libs#shlibs:Depends=}, ca-certificates, libdbus-1-3, libegl1, libfontconfig1, libgl1, libwayland-client0, libwayland-cursor0, libwayland-egl1, libx11-6, libx11-xcb1, libxfixes3, libxi6, libxkbcommon-x11-0, hicolor-icon-theme
Recommends: fonts-dejavu-core, fonts-noto-color-emoji, libgl1-mesa-dri, git, xdg-desktop-portal, xdg-utils
Description: Native desktop client for Claude Code and Codex
 Work with multiple agent chats in a shared window. Provider command-line
 tools and accounts are configured separately by each user.
EOF
(cd "$stage" && find usr -type f -print0 | LC_ALL=C sort -z | xargs -0 md5sum > DEBIAN/md5sums)
dpkg-deb --root-owner-group -Zxz -z6 --build "$stage" "$temp/syntra.deb"
dpkg-deb --raw-extract "$temp/syntra.deb" "$temp/check"
(cd "$temp/check" && md5sum --quiet -c DEBIAN/md5sums)
cmp "$temp/check/usr/bin/syntra" "$binary"
test -s "$temp/check/usr/share/icons/hicolor/512x512/apps/syntra.png"
test ! -e "$temp/check/usr/share/icons/hicolor/1024x1024"
install -m644 "$temp/syntra.deb" "$output"
sha256sum "$output"

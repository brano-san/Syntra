#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
target=${CARGO_TARGET_DIR:-"$PWD/target"}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
[[ $(uname -m) == x86_64 ]]
cargo build --locked --profile dist -p syntra --bin syntra
binary="$target/dist/syntra"
[[ $("$binary" --version) == "Syntra $version" ]]
LC_ALL=C readelf -h "$binary" | grep 'Machine:.*X86-64'
name="syntra-$version-x86_64-linux"
out="$target/packages"
mkdir -p "$out"
temp=$(mktemp -d)
trap 'rm -rf -- "$temp"' EXIT
stage="$temp/$name"
mkdir -p "$stage/bin" "$stage/assets/icon" "$stage/scripts"
install -m 755 "$binary" "$stage/bin/syntra"
install -m 755 scripts/install-linux.sh "$stage/scripts/"
cp LICENSE THIRD-PARTY.md README.md "$stage/"
cp assets/syntra.desktop "$stage/assets/"
cp -r assets/icon/hicolor "$stage/assets/icon/"
tar -C "$temp" -czf "$out/$name.tar.gz" "$name"
mkdir "$temp/check"
tar -C "$temp/check" -xzf "$out/$name.tar.gz"
cd "$temp/check/$name"
cmp bin/syntra "$stage/bin/syntra"
PREFIX=/usr/local DESTDIR="$temp/install" sh scripts/install-linux.sh ./bin/syntra
[[ $("$temp/install/usr/local/bin/syntra" --version) == "Syntra $version" ]]
test -e "$temp/install/usr/local/share/applications/syntra.desktop"
test -e "$temp/install/usr/local/share/icons/hicolor/512x512/apps/syntra.png"
test ! -e "$temp/install/usr/local/share/icons/hicolor/1024x1024"

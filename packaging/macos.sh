#!/bin/bash
# Run from the rterm repository root with a fresh output directory.
set -euo pipefail
terminal=${1:?path to rterm binary}
rook=${2:?Rook checkout with target/release binaries}
out=${3:?output directory}
version=$("$terminal" --version)
version=${version#rterm }
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[a-zA-Z0-9.-]+)?$ ]]
app="$out/rterm.app"
mkdir -p "$out"
mkdir "$app"
bin="$app/Contents/MacOS"
resources="$app/Contents/Resources"
mkdir -p "$bin" "$resources"
install -m 755 "$terminal" "$bin/rterm"
for helper in rook rookd; do
    install -m 755 "$rook/target/release/$helper" "$bin/$helper"
    codesign --force --sign - "$bin/$helper"
    [[ $("$bin/$helper" --version) == "$helper 0.23.2" ]]
done
for license in LICENSE-MIT LICENSE-APACHE; do
    cp "$license" "$resources/$license"
    cp "$rook/$license" "$resources/rook-$license"
done
icons="$out/rterm.iconset"
mkdir "$icons"
for size in 16 32 128 256 512; do
    for scale in 1 2; do
        pixels=$((size * scale))
        name="icon_${size}x${size}"
        if [[ $scale == 2 ]]; then name+="@2x"; fi
        sips -z "$pixels" "$pixels" crates/rterm-app/assets/rterm.png --out "$icons/$name.png" >/dev/null
    done
done
iconutil -c icns "$icons" -o "$resources/rterm.icns"
plist="$app/Contents/Info.plist"
plutil -create xml1 "$plist"
plutil -insert CFBundleName -string rterm "$plist"
plutil -insert CFBundleExecutable -string rterm "$plist"
plutil -insert CFBundleIdentifier -string local.aslava12.rterm "$plist"
plutil -insert CFBundleIconFile -string rterm.icns "$plist"
plutil -insert CFBundlePackageType -string APPL "$plist"
plutil -insert CFBundleShortVersionString -string "${version%%-*}" "$plist"
plutil -insert CFBundleVersion -string "${version%%-*}" "$plist"
plutil -insert LSApplicationCategoryType -string public.app-category.developer-tools "$plist"
plutil -insert NSHighResolutionCapable -bool YES "$plist"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
ditto -c -k --keepParent "$app" "$out/rterm-v$version-aarch64-apple-darwin-with-rook.zip"

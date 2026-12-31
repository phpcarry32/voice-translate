#!/bin/bash
# Builds "Voice Translate.app" for Apple and Intel Macs, and the ZIP file with
# its checksum, in the folder "dist". Runs on a Mac.
set -euo pipefail
cd "$(dirname "$0")/.."
export MACOSX_DEPLOYMENT_TARGET=12.0

targets=(aarch64-apple-darwin x86_64-apple-darwin)
rustup target add "${targets[@]}"
for t in "${targets[@]}"; do
  cargo build --locked --release --bin voice-translate --target "$t"
done

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
app="dist/Voice Translate.app"
rm -rf dist
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
lipo -create -output "$app/Contents/MacOS/voice-translate" \
  target/{aarch64,x86_64}-apple-darwin/release/voice-translate
sed "s/VERSION/$version/" assets/Info.plist > "$app/Contents/Info.plist"

icons=$(mktemp -d)/icon.iconset
mkdir "$icons"
for s in 16 32 128 256; do
  sips -z $s $s assets/icon.png --out "$icons/icon_${s}x$s.png" > /dev/null
done
cp "$icons/icon_32x32.png" "$icons/icon_16x16@2x.png"
cp "$icons/icon_256x256.png" "$icons/icon_128x128@2x.png"
iconutil --convert icns --output "$app/Contents/Resources/icon.icns" "$icons"

# Not a paid Apple signature; Apple chips only run programs that have one.
codesign --force --sign - "$app"
codesign --verify --strict "$app"
cd dist
ditto -c -k --keepParent "Voice Translate.app" voice-translate-mac.zip
shasum -a 256 voice-translate-mac.zip > voice-translate-mac.zip.sha256
ls -l voice-translate-mac.zip

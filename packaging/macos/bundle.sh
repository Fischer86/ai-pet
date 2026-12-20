#!/bin/bash
# Assemble Kaze.app. Usage : packaging/macos/bundle.sh <binaire> <dossier de sortie>
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
bin=$1
app="$2/Kaze.app"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin" "$app/Contents/MacOS/ai-pet"
chmod 755 "$app/Contents/MacOS/ai-pet"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/Kaze.iconset"
for size in 16 32 128 256; do
    sips -z $size $size "$root/assets/icon.png" --out "$tmp/Kaze.iconset/icon_${size}x${size}.png" >/dev/null
    double=$((size * 2))
    sips -z $double $double "$root/assets/icon.png" --out "$tmp/Kaze.iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$tmp/Kaze.iconset" -o "$app/Contents/Resources/Kaze.icns"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>Kaze</string>
    <key>CFBundleDisplayName</key><string>Kaze</string>
    <key>CFBundleIdentifier</key><string>io.github.fischer86.kaze</string>
    <key>CFBundleExecutable</key><string>ai-pet</string>
    <key>CFBundleIconFile</key><string>Kaze</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>LSMinimumSystemVersion</key><string>11.0</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.utilities</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSAppSleepDisabled</key><true/>
    <key>NSAppleEventsUsageDescription</key><string>Kaze pilote la musique et le système quand tu le lui demandes.</string>
</dict>
</plist>
PLIST

# Signature locale : obligatoire pour démarrer sur Apple Silicon.
codesign --force --deep --sign - "$app"
echo "$app"

#!/bin/sh
# Wraps a built kubehuman binary in a macOS app bundle (R18).
# Usage: scripts/bundle-macos.sh <binary> <out-dir>
# Creates <out-dir>/KubeHuman.app, ad-hoc signed.
set -eu

if [ $# -ne 2 ]; then
    echo "usage: $0 <binary> <out-dir>" >&2
    exit 2
fi

bin=$1
out=$2
root=$(cd "$(dirname "$0")/.." && pwd)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -n 1)
app="$out/KubeHuman.app"

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin" "$app/Contents/MacOS/kubehuman"
cp "$root/crates/kubehuman/assets/app-icon/AppIcon.icns" "$app/Contents/Resources/AppIcon.icns"

cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>KubeHuman</string>
    <key>CFBundleDisplayName</key><string>KubeHuman</string>
    <key>CFBundleIdentifier</key><string>io.github.tongium.kubehuman</string>
    <key>CFBundleExecutable</key><string>kubehuman</string>
    <key>CFBundleIconFile</key><string>AppIcon</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>LSMinimumSystemVersion</key><string>12.0</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF

codesign --force --sign - "$app" >/dev/null 2>&1 || echo "warning: ad-hoc signing failed; the app may still run" >&2
echo "$app"

#!/usr/bin/env bash
# Builds "iPhone Link.app" for macOS: a release build, an Info.plist with the
# local network permission text and the Bonjour services the app looks for,
# the icon from the Windows app's assets, and an ad-hoc code signature.
#
# Usage (on a Mac, from anywhere):
#   apps/iphone-link-mac/bundle.sh             # this Mac's architecture
#   apps/iphone-link-mac/bundle.sh --universal # Apple silicon + Intel
#
# The app ends up in rust-v4/target/bundle/iPhone Link.app.

set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
WORKSPACE="$(cd "$HERE/../.." && pwd)"
APP_NAME="iPhone Link"
BIN_NAME="iphone-link-mac"
BUNDLE_ID="io.github.fav-devs.iphone-link"
LOGO="$WORKSPACE/apps/iphone-link-desktop/ui/assets/logo.png"
OUT_DIR="$WORKSPACE/target/bundle"
APP="$OUT_DIR/$APP_NAME.app"

UNIVERSAL=0
for arg in "$@"; do
    case "$arg" in
        --universal) UNIVERSAL=1 ;;
        -h|--help) sed -n '2,11p' "$0"; exit 0 ;;
        *) echo "unknown option: $arg" >&2; exit 2 ;;
    esac
done

if [[ "$(uname -s)" != "Darwin" ]]; then
    echo "bundle.sh needs macOS (sips, iconutil and codesign)." >&2
    exit 1
fi

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$HERE/Cargo.toml" | head -n 1)"
VERSION="${VERSION:-0.0.0}"

cd "$WORKSPACE"
if [[ "$UNIVERSAL" == 1 ]]; then
    rustup target add aarch64-apple-darwin x86_64-apple-darwin >/dev/null
    cargo build --release -p "$BIN_NAME" --target aarch64-apple-darwin
    cargo build --release -p "$BIN_NAME" --target x86_64-apple-darwin
    BIN_BUILT="$OUT_DIR/$BIN_NAME-universal"
    mkdir -p "$OUT_DIR"
    lipo -create -output "$BIN_BUILT" \
        "target/aarch64-apple-darwin/release/$BIN_NAME" \
        "target/x86_64-apple-darwin/release/$BIN_NAME"
else
    cargo build --release -p "$BIN_NAME"
    BIN_BUILT="target/release/$BIN_NAME"
fi

echo "Making $APP"
rm -rf "${APP:?}"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN_BUILT" "$APP/Contents/MacOS/$BIN_NAME"
chmod 755 "$APP/Contents/MacOS/$BIN_NAME"

# Icon: every size iconutil wants, scaled from the Windows app's logo.
ICONSET="$OUT_DIR/AppIcon.iconset"
rm -rf "${ICONSET:?}"
mkdir -p "$ICONSET"
for size in 16 32 128 256 512; do
    sips -z "$size" "$size" "$LOGO" --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
    double=$((size * 2))
    sips -z "$double" "$double" "$LOGO" --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns"
rm -rf "${ICONSET:?}"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleDisplayName</key>
    <string>$APP_NAME</string>
    <key>CFBundleName</key>
    <string>$APP_NAME</string>
    <key>CFBundleExecutable</key>
    <string>$BIN_NAME</string>
    <key>CFBundleIdentifier</key>
    <string>$BUNDLE_ID</string>
    <key>CFBundleIconFile</key>
    <string>AppIcon</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>$VERSION</string>
    <key>CFBundleVersion</key>
    <string>$VERSION</string>
    <key>LSMinimumSystemVersion</key>
    <string>11.0</string>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.utilities</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSSupportsAutomaticGraphicsSwitching</key>
    <true/>
    <key>NSLocalNetworkUsageDescription</key>
    <string>iPhone Link finds your iPhone on the local network to mirror it over Wi-Fi.</string>
    <key>NSBonjourServices</key>
    <array>
        <string>_remotepairing._tcp</string>
        <string>_remotepairing-manual-pairing._tcp</string>
        <string>_apple-mobdev2._tcp</string>
        <string>_remoted._tcp</string>
    </array>
</dict>
</plist>
PLIST

if command -v plutil >/dev/null; then
    plutil -lint "$APP/Contents/Info.plist"
fi

# Ad-hoc signature: enough for macOS to remember the Local Network
# permission for this app (it is tied to the code signature).
codesign --force --deep --sign - --identifier "$BUNDLE_ID" "$APP"
codesign --verify --verbose=1 "$APP"

echo
echo "Done: $APP"
echo "Run it with:  open \"$APP\""
echo "Or, to see its log:  \"$APP/Contents/MacOS/$BIN_NAME\""

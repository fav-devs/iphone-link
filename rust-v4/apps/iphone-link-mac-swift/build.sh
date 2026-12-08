#!/usr/bin/env bash
# Builds the native "iPhone Link.app" (SwiftUI + the Rust engine).
#
# Needs: macOS 26 or later, Xcode 26 or later, Rust (rustup.rs) and XcodeGen
# (brew install xcodegen).
#
#   ./build.sh               # this Mac's architecture, Release
#   ./build.sh --universal   # Apple silicon + Intel
#   ./build.sh --open        # open the Xcode project instead of building
#   DEVELOPMENT_TEAM=ABCDE12345 ./build.sh   # sign with your team, so macOS keeps
#                            # the Screen Recording and Accessibility permissions
#                            # (the Simulator link) between builds
#
# The app ends up in rust-v4/target/native/iPhone Link.app.

set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
WORKSPACE="$(cd "$HERE/../.." && pwd)"
OUT_DIR="$WORKSPACE/target/native"
APP_NAME="iPhone Link"

UNIVERSAL=0
OPEN=0
for arg in "$@"; do
    case "$arg" in
        --universal) UNIVERSAL=1 ;;
        --open) OPEN=1 ;;
        -h|--help) sed -n '2,12p' "$0"; exit 0 ;;
        *) echo "unknown option: $arg" >&2; exit 2 ;;
    esac
done

if [[ "$(uname -s)" != "Darwin" ]]; then
    echo "build.sh needs macOS with Xcode." >&2
    exit 1
fi
if ! command -v xcodegen >/dev/null 2>&1; then
    echo "XcodeGen is missing. Install it with: brew install xcodegen" >&2
    exit 1
fi

cd "$HERE"
xcodegen generate --quiet
if [[ "$OPEN" == 1 ]]; then
    open iPhoneLink.xcodeproj
    exit 0
fi

# This Mac's architecture only, unless --universal: Release builds every
# architecture by default, and the Rust engine is built for the same ones.
ARCHS_ARG=(ARCHS="$(uname -m)" ONLY_ACTIVE_ARCH=YES)
if [[ "$UNIVERSAL" == 1 ]]; then
    ARCHS_ARG=(ARCHS="arm64 x86_64" ONLY_ACTIVE_ARCH=NO)
fi

SIGN_ARGS=()
if [[ -n "${DEVELOPMENT_TEAM:-}" ]]; then
    SIGN_ARGS=(-allowProvisioningUpdates CODE_SIGN_STYLE=Automatic "CODE_SIGN_IDENTITY=Apple Development" DEVELOPMENT_TEAM="$DEVELOPMENT_TEAM")
fi

xcodebuild \
    -project iPhoneLink.xcodeproj \
    -scheme iPhoneLink \
    -configuration Release \
    -derivedDataPath "$HERE/build/DerivedData" \
    ${ARCHS_ARG[@]+"${ARCHS_ARG[@]}"} \
    ${SIGN_ARGS[@]+"${SIGN_ARGS[@]}"} \
    build

BUILT="$HERE/build/DerivedData/Build/Products/Release/$APP_NAME.app"
mkdir -p "$OUT_DIR"
rm -rf "${OUT_DIR:?}/$APP_NAME.app"
cp -R "$BUILT" "$OUT_DIR/"

echo
echo "Done: $OUT_DIR/$APP_NAME.app"
echo "Run it with:  open \"$OUT_DIR/$APP_NAME.app\""
echo "Or, to see its log:  \"$OUT_DIR/$APP_NAME.app/Contents/MacOS/$APP_NAME\""

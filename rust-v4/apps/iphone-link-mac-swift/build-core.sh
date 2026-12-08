#!/usr/bin/env bash
# Builds the Rust engine (apps/iphone-link-mac-core) as a static library for
# the architectures Xcode is building, into build/core/libiphone_link_mac_core.a.
# Xcode runs this before compiling the Swift code; it also works on its own:
#   ./build-core.sh                 # this Mac's architecture
#   ARCHS="arm64 x86_64" ./build-core.sh

set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
WORKSPACE="$(cd "$HERE/../.." && pwd)"
OUT="$HERE/build/core"
LIB="libiphone_link_mac_core.a"

# Xcode starts scripts with a minimal PATH.
if ! command -v cargo >/dev/null 2>&1; then
    [[ -f "$HOME/.cargo/env" ]] && source "$HOME/.cargo/env"
    export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
fi
if ! command -v cargo >/dev/null 2>&1; then
    echo "error: cargo not found. Install Rust from https://rustup.rs and build again." >&2
    exit 1
fi

ARCHS="${ARCHS:-$(uname -m)}"
# The engine is always built optimized: a debug build decodes video too slowly.
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-26.0}"

built=()
cd "$WORKSPACE"
for arch in $ARCHS; do
    case "$arch" in
        arm64) triple=aarch64-apple-darwin ;;
        x86_64) triple=x86_64-apple-darwin ;;
        *) echo "warning: skipping unsupported architecture $arch" >&2; continue ;;
    esac
    rustup target add "$triple" >/dev/null 2>&1 || true
    echo "Building the Rust engine for $triple..."
    cargo build --release -p iphone-link-mac-core --target "$triple"
    built+=("$WORKSPACE/target/$triple/release/$LIB")
done

if [[ ${#built[@]} -eq 0 ]]; then
    echo "error: no architecture to build (ARCHS=$ARCHS)" >&2
    exit 1
fi

mkdir -p "$OUT"
if [[ ${#built[@]} -eq 1 ]]; then
    cp -f "${built[0]}" "$OUT/$LIB.tmp"
else
    lipo -create -output "$OUT/$LIB.tmp" "${built[@]}"
fi
mv -f "$OUT/$LIB.tmp" "$OUT/$LIB"
echo "Rust engine ready: $OUT/$LIB"

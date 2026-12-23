#!/usr/bin/env bash
# Build a local QuickShare+.app, Share Extension included, for Apple Silicon, Intel or both.
# Usage: ./scripts/build-mac.sh [arm64|intel|universal]
set -euo pipefail
cd "$(dirname "$0")/.."

case "${1:-arm64}" in
  arm64) TARGET=aarch64-apple-darwin; RUST_TARGETS=("$TARGET"); ARCHS=(arm64) ;;
  intel) TARGET=x86_64-apple-darwin; RUST_TARGETS=("$TARGET"); ARCHS=(x86_64) ;;
  universal)
    TARGET=universal-apple-darwin
    RUST_TARGETS=(aarch64-apple-darwin x86_64-apple-darwin)
    ARCHS=(arm64 x86_64)
    ;;
  *) echo "Usage: $0 [arm64|intel|universal]" >&2; exit 1 ;;
esac

rustup target add "${RUST_TARGETS[@]}"
pnpm tauri build --target "$TARGET" --bundles app

APP="target/$TARGET/release/bundle/macos/QuickShare+.app"
BUILD_TARGET="$TARGET" ./scripts/build-share-extension.sh "$APP"

# A bundle with one part built for the wrong processor only fails on the user's Mac.
for bin in "$APP/Contents/MacOS/"* "$APP/Contents/PlugIns/"*.appex/Contents/MacOS/*; do
  built=" $(lipo -archs "$bin") "
  for arch in "${ARCHS[@]}"; do
    [[ "$built" == *" $arch "* ]] || { echo "$bin is not built for $arch" >&2; exit 1; }
  done
done
codesign --verify --deep --strict "$APP"
echo "Built $APP (${ARCHS[*]})"

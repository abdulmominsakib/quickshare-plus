#!/usr/bin/env bash
# Build and embed QuickSharePlusShare.appex into a QuickShare+.app bundle.
# Usage: ./scripts/build-share-extension.sh /path/to/QuickShare+.app
set -euo pipefail
cd "$(dirname "$0")/.."

APP_PATH="${1:?Usage: $0 /path/to/QuickShare+.app}"
if [[ ! -d "$APP_PATH" ]]; then
  echo "App bundle not found: $APP_PATH" >&2
  exit 1
fi

EXT_SRC="macos/ShareExtension"
EXT_NAME="QuickSharePlusShare"
EXT_BUNDLE="$APP_PATH/Contents/PlugIns/${EXT_NAME}.appex"
BUILD_TARGET="${BUILD_TARGET:-aarch64-apple-darwin}"
SDK_PATH="$(xcrun --show-sdk-path --sdk macosx)"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

compile_arch() {
  local swift_target="$1"
  local out_bin="$2"
  swiftc \
    -application-extension \
    -O \
    -sdk "$SDK_PATH" \
    -target "$swift_target" \
    -module-name "$EXT_NAME" \
    -framework AppKit \
    -framework Foundation \
    -framework UniformTypeIdentifiers \
    -Xlinker -e -Xlinker _NSExtensionMain \
    "$EXT_SRC/ShareViewController.swift" \
    -o "$out_bin"
}

echo "Building ${EXT_NAME}.appex (${BUILD_TARGET})..."
if [[ "$BUILD_TARGET" == "universal-apple-darwin" ]]; then
  compile_arch "arm64-apple-macosx13.0" "$TMP_DIR/${EXT_NAME}-arm64"
  compile_arch "x86_64-apple-macosx13.0" "$TMP_DIR/${EXT_NAME}-x86_64"
  lipo -create -output "$TMP_DIR/$EXT_NAME" \
    "$TMP_DIR/${EXT_NAME}-arm64" \
    "$TMP_DIR/${EXT_NAME}-x86_64"
elif [[ "$BUILD_TARGET" == "x86_64-apple-darwin" ]]; then
  compile_arch "x86_64-apple-macosx13.0" "$TMP_DIR/$EXT_NAME"
else
  compile_arch "arm64-apple-macosx13.0" "$TMP_DIR/$EXT_NAME"
fi

rm -rf "$EXT_BUNDLE"
mkdir -p "$EXT_BUNDLE/Contents/MacOS" "$EXT_BUNDLE/Contents/Resources"
cp "$TMP_DIR/$EXT_NAME" "$EXT_BUNDLE/Contents/MacOS/$EXT_NAME"
chmod +x "$EXT_BUNDLE/Contents/MacOS/$EXT_NAME"
cp "$EXT_SRC/Info.plist" "$EXT_BUNDLE/Contents/Info.plist"
cp "src-tauri/icons/icon.icns" "$EXT_BUNDLE/Contents/Resources/icon.icns"

# Sync version & build number from the host app's Info.plist if present.
if [[ -f "$APP_PATH/Contents/Info.plist" ]]; then
  HOST_VER=$(/usr/libexec/PlistBuddy -c "Print :CFBundleShortVersionString" "$APP_PATH/Contents/Info.plist" 2>/dev/null || true)
  HOST_BUILD=$(/usr/libexec/PlistBuddy -c "Print :CFBundleVersion" "$APP_PATH/Contents/Info.plist" 2>/dev/null || true)
  if [[ -n "$HOST_VER" ]]; then
    /usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $HOST_VER" "$EXT_BUNDLE/Contents/Info.plist"
  fi
  if [[ -n "$HOST_BUILD" ]]; then
    /usr/libexec/PlistBuddy -c "Set :CFBundleVersion $HOST_BUILD" "$EXT_BUNDLE/Contents/Info.plist"
  fi
fi

# Sign inside-out: .appex first with sandbox entitlements, then the host .app.
if [[ -n "${APPLE_SIGNING_IDENTITY:-}" ]]; then
  echo "Signing ${EXT_NAME}.appex with Developer ID..."
  codesign --force --options runtime --timestamp \
    --entitlements "$EXT_SRC/ShareExtension.entitlements" \
    --sign "$APPLE_SIGNING_IDENTITY" \
    "$EXT_BUNDLE"

  echo "Re-signing host app bundle..."
  codesign --force --options runtime --timestamp \
    --sign "$APPLE_SIGNING_IDENTITY" \
    "$APP_PATH"
else
  echo "Ad-hoc signing ${EXT_NAME}.appex (set APPLE_SIGNING_IDENTITY for release signing)..."
  codesign --force --entitlements "$EXT_SRC/ShareExtension.entitlements" --sign - "$EXT_BUNDLE"
  codesign --force --sign - "$APP_PATH"
fi

echo "Embedded ${EXT_BUNDLE}"

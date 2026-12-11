#!/usr/bin/env bash
# Build, sign, notarize and staple QuickShare+ for macOS. Reads credentials from .env.
set -euo pipefail
cd "$(dirname "$0")/.."

[[ -f .env ]] || { echo "Missing .env (copy .env.example)"; exit 1; }
set -a; source .env; set +a

: "${APPLE_SIGNING_IDENTITY:?Set APPLE_SIGNING_IDENTITY in .env}"
: "${APPLE_ID:?Set APPLE_ID in .env}" "${APPLE_PASSWORD:?Set APPLE_PASSWORD in .env}" "${APPLE_TEAM_ID:?Set APPLE_TEAM_ID in .env}"

TARGET="${BUILD_TARGET:-aarch64-apple-darwin}"
if [[ "$TARGET" == "universal-apple-darwin" ]]; then
  rustup target add aarch64-apple-darwin x86_64-apple-darwin
else
  rustup target add "$TARGET"
fi

pnpm install --frozen-lockfile
# Build the .app first without notarizing yet so we can embed and sign the Share Extension.
env -u APPLE_ID -u APPLE_PASSWORD -u APPLE_TEAM_ID pnpm tauri build --target "$TARGET" --bundles app

BUNDLE="target/$TARGET/release/bundle"
[[ -d "$BUNDLE" ]] || BUNDLE="src-tauri/target/$TARGET/release/bundle"
APP=$(ls -d "$BUNDLE"/macos/*.app | head -1)

# Compile, embed, and sign the native macOS Share Extension inside the .app bundle.
BUILD_TARGET="$TARGET" ./scripts/build-share-extension.sh "$APP"

# Notarize + staple the .app (with embedded Share Extension).
echo "Notarizing app bundle..."
APP_ZIP="$BUNDLE/macos/QuickShare+.zip"
rm -f "$APP_ZIP"
ditto -c -k --keepParent "$APP" "$APP_ZIP"
xcrun notarytool submit "$APP_ZIP" --apple-id "$APPLE_ID" --password "$APPLE_PASSWORD" --team-id "$APPLE_TEAM_ID" --wait
rm -f "$APP_ZIP"
xcrun stapler staple "$APP"

# Package into a signed, notarized DMG.
VERSION=$(/usr/libexec/PlistBuddy -c "Print :CFBundleShortVersionString" "$APP/Contents/Info.plist")
ARCH_LABEL="aarch64"
[[ "$TARGET" == "x86_64-apple-darwin" ]] && ARCH_LABEL="x64"
[[ "$TARGET" == "universal-apple-darwin" ]] && ARCH_LABEL="universal"
DMG_DIR="$BUNDLE/dmg"
mkdir -p "$DMG_DIR"
DMG="$DMG_DIR/QuickShare+_${VERSION}_${ARCH_LABEL}.dmg"
rm -f "$DMG"

DMG_STAGE="$(mktemp -d)"
cp -R "$APP" "$DMG_STAGE/"
ln -s /Applications "$DMG_STAGE/Applications"
hdiutil create -volname "QuickShare+" -srcfolder "$DMG_STAGE" -ov -format UDZO "$DMG"
rm -rf "$DMG_STAGE"

echo "Notarizing DMG..."
codesign --force --timestamp --sign "$APPLE_SIGNING_IDENTITY" "$DMG"
xcrun notarytool submit "$DMG" --apple-id "$APPLE_ID" --password "$APPLE_PASSWORD" --team-id "$APPLE_TEAM_ID" --wait
xcrun stapler staple "$DMG"

echo "Verifying..."
spctl -a -vv -t exec "$APP"
xcrun stapler validate "$DMG"

mkdir -p release
rm -rf "release/$(basename "$APP")"
cp -R "$APP" release/
cp "$DMG" release/
echo "Done: release/$(basename "$DMG")"

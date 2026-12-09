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
# Tauri signs with hardened runtime + notarizes + staples the .app when the vars above are set.
pnpm tauri build --target "$TARGET" --bundles app,dmg

BUNDLE="target/$TARGET/release/bundle"
[[ -d "$BUNDLE" ]] || BUNDLE="src-tauri/target/$TARGET/release/bundle"
APP=$(ls -d "$BUNDLE"/macos/*.app | head -1)
DMG=$(ls "$BUNDLE"/dmg/*.dmg | head -1)

# Notarize + staple the DMG too (Tauri only notarizes the .app).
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

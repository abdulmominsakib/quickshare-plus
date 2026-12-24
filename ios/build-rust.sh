#!/bin/sh
# Builds the Rust engine for the platform Xcode is building. Run by the "Build Rust engine" phase.
set -eu
cd "$SRCROOT/.."
profile=debug; flag=
[ "$CONFIGURATION" = Release ] && { profile=release; flag=--release; }

libs=
for arch in $ARCHS; do
  case "$PLATFORM_NAME-$arch" in
    iphoneos-arm64) target=aarch64-apple-ios ;;
    iphonesimulator-arm64) target=aarch64-apple-ios-sim ;;
    iphonesimulator-x86_64) target=x86_64-apple-ios ;;
    *) echo "error: unsupported platform $PLATFORM_NAME-$arch"; exit 1 ;;
  esac
  # A clean environment: Xcode's iOS SDKROOT breaks build scripts that run on the Mac.
  env -i HOME="$HOME" PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin" \
    DEVELOPER_DIR="$DEVELOPER_DIR" IPHONEOS_DEPLOYMENT_TARGET="$IPHONEOS_DEPLOYMENT_TARGET" \
    cargo build --locked -p qsp-ios --lib --target "$target" $flag
  libs="$libs target/$target/$profile/libqsp_ios.a"
done
mkdir -p "$BUILT_PRODUCTS_DIR"
lipo -create $libs -output "$BUILT_PRODUCTS_DIR/libqsp_ios.a"

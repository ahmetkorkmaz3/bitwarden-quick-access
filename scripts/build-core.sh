#!/usr/bin/env bash
# Builds the Rust core for the macOS app:
#   1. quickvault-ffi for aarch64-apple-darwin and x86_64-apple-darwin
#   2. build/libquickvault_ffi.a (universal, lipo)
#   3. the Swift bindings in app/QuickVaultCore/Generated/quickvault_ffi.swift
#   4. the C header and module.modulemap (module quickvault_ffiFFI) in build/include/
#   5. build/QuickVaultFFI.xcframework
#
# Usage: scripts/build-core.sh [debug|release|Debug|Release]   (default: debug)
# The capitalized forms are Xcode's $CONFIGURATION values.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

# Xcode runs build phases with a short PATH.
export PATH="$HOME/.cargo/bin:$PATH"
# The app's minimum macOS version (see the plan): the static library must not be newer.
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-14.0}"

case "${1:-debug}" in
  debug | Debug)
    PROFILE_DIR=debug
    PROFILE_FLAG=()
    ;;
  release | Release)
    PROFILE_DIR=release
    PROFILE_FLAG=(--release)
    ;;
  *)
    echo "usage: $0 [debug|release|Debug|Release]" >&2
    exit 64
    ;;
esac

TARGETS=(aarch64-apple-darwin x86_64-apple-darwin)
BUILD="$ROOT/build"
INCLUDE="$BUILD/include"
GENERATED="$ROOT/app/QuickVaultCore/Generated"
LIB=libquickvault_ffi

# 1. Both architectures. (The bash form ${arr[@]+...} keeps `set -u` quiet on an empty array.)
for target in "${TARGETS[@]}"; do
  cargo build -p quickvault-ffi --target "$target" ${PROFILE_FLAG[@]+"${PROFILE_FLAG[@]}"}
done

# 2. The universal static library.
mkdir -p "$BUILD"
lipo -create \
  "$ROOT/target/aarch64-apple-darwin/$PROFILE_DIR/$LIB.a" \
  "$ROOT/target/x86_64-apple-darwin/$PROFILE_DIR/$LIB.a" \
  -output "$BUILD/$LIB.a"

# 3. The Swift bindings, from the metadata of the aarch64 dylib.
rm -rf "$GENERATED"
mkdir -p "$GENERATED"
cargo run -q -p uniffi-bindgen -- generate \
  --library "$ROOT/target/aarch64-apple-darwin/$PROFILE_DIR/$LIB.dylib" \
  --language swift \
  --out-dir "$GENERATED"

# 4. The header and the module map go next to the library, not into the Swift sources.
rm -rf "$INCLUDE"
mkdir -p "$INCLUDE"
mv "$GENERATED/quickvault_ffiFFI.h" "$INCLUDE/"
mv "$GENERATED/quickvault_ffiFFI.modulemap" "$INCLUDE/module.modulemap"

# 5. The XCFramework (the old one is removed first; xcodebuild refuses to overwrite).
rm -rf "$BUILD/QuickVaultFFI.xcframework"
xcodebuild -create-xcframework \
  -library "$BUILD/$LIB.a" \
  -headers "$INCLUDE" \
  -output "$BUILD/QuickVaultFFI.xcframework" >/dev/null

echo "built $BUILD/QuickVaultFFI.xcframework ($PROFILE_DIR)"
echo "swift $GENERATED/quickvault_ffi.swift"

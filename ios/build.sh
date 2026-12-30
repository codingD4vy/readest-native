#!/bin/bash
# Build an unsigned ARM64 app bundle only. No provisioning, installation or launch.
set -euo pipefail
cd "$(dirname "$0")/.."
export IPHONEOS_DEPLOYMENT_TARGET=16.0
case "${1:-simulator}" in
    simulator) sdk=iphonesimulator; target=aarch64-apple-ios-sim; triple=arm64-apple-ios16.0-simulator ;;
    device) sdk=iphoneos; target=aarch64-apple-ios; triple=arm64-apple-ios16.0 ;;
    *) echo "Usage: $0 [simulator|device]" >&2; exit 2 ;;
esac
sdkroot=$(xcrun --sdk "$sdk" --show-sdk-path) || {
    echo "The $sdk SDK requires full Xcode. Set DEVELOPER_DIR to its Contents/Developer." >&2
    exit 1
}
# Keep host build scripts on macOS. rustc and cc select the SDK from the target.
export CARGO_TARGET_DIR="$PWD/target"
out="$CARGO_TARGET_DIR/$target/quick"
mkdir -p "$out"
cargo rustc --color never --locked --profile quick -p readest-ios --target "$target" -- --print native-static-libs 2>&1 | tee "$out/link.log"
flags=$(sed -n 's/^note: native-static-libs: //p' "$out/link.log" | tail -1)
test -n "$flags" || { echo 'Missing native libraries from rustc' >&2; exit 1; }
read -r -a libs <<< "$flags"
app="$out/Readest.app"
mkdir -p "$app"
plutil -convert binary1 -o "$app/Info.plist" ios/Info.plist
xcrun --sdk "$sdk" clang -target "$triple" -isysroot "$sdkroot" -fobjc-arc -fblocks \
    ios/main.m "$out/libreadest_ios.a" "${libs[@]}" -framework UIKit -framework QuartzCore \
    -framework Metal -framework Foundation -framework UniformTypeIdentifiers -lc++ \
    -Wl,-dead_strip,-no_adhoc_codesign -o "$app/Readest"
echo "Unsigned app at $app"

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
profile=${2:-quick}
out="$CARGO_TARGET_DIR/$target/$profile"
mkdir -p "$out"
# ort-sys selects the static framework. Only model data is optional at runtime.
ort="$CARGO_TARGET_DIR/onnxruntime-ios"
mkdir -p "$ort"
package="$ort/onnxruntime.nupkg"
checksum=a9150bc2992cbbb6722070da9910e1ffa989a8bfc67bdd5bb8e745ca755641db
if ! echo "$checksum  $package" | shasum -a 256 -c - 2>/dev/null; then
    curl -fsSL --retry 3 --proto '=https' 'https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/1.32.0/microsoft.ml.onnxruntime.1.32.0.nupkg' -o "$package"
    echo "$checksum  $package" | shasum -a 256 -c -
fi
export ORT_IOS_XCFWK_PATH="$ort/onnxruntime.xcframework"
slice=ios-arm64
if [[ "$sdk" == iphonesimulator ]]; then slice=ios-arm64_x86_64-simulator; fi
unzip -p "$package" runtimes/ios/native/onnxruntime.xcframework.zip > "$out/ios.zip"
unzip -qo "$out/ios.zip" "onnxruntime.xcframework/$slice/*" -d "$ort"
cargo rustc --color never --locked --profile "$profile" -p readest-ios --target "$target" -- --print native-static-libs 2>&1 | tee "$out/link.log"
flags=$(sed -n 's/^note: native-static-libs: //p' "$out/link.log" | tail -1)
test -n "$flags" || { echo 'Missing native libraries from rustc' >&2; exit 1; }
read -r -a libs <<< "$flags"
app="$out/Readest.app"
mkdir -p "$app"
for file in LICENSE ThirdPartyNotices.txt; do
    unzip -p "$package" "$file" > "$app/onnxruntime-$file"
done
plutil -convert binary1 -o "$app/Info.plist" ios/Info.plist
xcrun --sdk "$sdk" clang -target "$triple" -isysroot "$sdkroot" -fobjc-arc -fblocks \
    ios/main.m "$out/libreadest_ios.a" -F"$ORT_IOS_XCFWK_PATH/$slice" "${libs[@]}" -framework UIKit -framework QuartzCore \
    -framework Metal -framework Foundation -framework UniformTypeIdentifiers -framework Network -lz -lsqlite3 -lc++ \
    -Wl,-dead_strip,-no_adhoc_codesign -o "$app/Readest"
echo "Unsigned app at $app"

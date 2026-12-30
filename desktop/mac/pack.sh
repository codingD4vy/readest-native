#!/bin/sh
# Makes an app of a build, for a Mac: pack.sh PROFILE. It is signed by nobody, so a Mac asks before it opens it.
set -e
cd "$(dirname "$0")/../.."; app="target/$1/Readest Native.app"; rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp desktop/mac/Info.plist "$app/Contents/"
cp "target/$1/readest-native" "target/$1/readest-browser" "$app/Contents/MacOS/"
cp "target/$1/libonnxruntime.dylib" "$app/Contents/MacOS/"
cp "target/$1"/onnxruntime-* "$app/Contents/Resources/"
sips -z 512 512 mobile/res/mipmap-xxxhdpi/ic_launcher_foreground.png --out "target/$1/icon.png" >/dev/null
sips -s format icns "target/$1/icon.png" --out "$app/Contents/Resources/icon.icns" >/dev/null
codesign --force --deep -s - "$app"
# A zip of the artifacts' own would forget what may be run.
ditto -c -k --keepParent "$app" "target/$1/readest-native-mac.zip"

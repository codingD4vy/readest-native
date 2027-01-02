#!/bin/bash
# Makes the Android app with the SDK's own tools, without Gradle: mobile/apk.sh aarch64|x86_64 [cargo profile]
# Needs ANDROID_HOME with build tools, a platform and an NDK, and Rust's target for the processor.
set -euo pipefail
cd "$(dirname "$0")/.."
arch=${1:-aarch64} profile=${2:-quick}
abi=$([ "$arch" = aarch64 ] && echo arm64-v8a || echo x86_64)
least=26
newest() { ls -d "$1"/* | sort -V | tail -1; }
ndk=${ANDROID_NDK_HOME:-$(newest "$ANDROID_HOME/ndk")}/toolchains/llvm/prebuilt/linux-x86_64
tools=$(newest "$ANDROID_HOME/build-tools") platform=$(ls -d "$ANDROID_HOME"/platforms/android-[0-9][0-9] | sort -V | tail -1)/android.jar
target=$arch-linux-android; under=${target//-/_}; upper=${under^^}
export "CC_$under=$ndk/bin/$target$least-clang" "CXX_$under=$ndk/bin/$target$least-clang++" "AR_$under=$ndk/bin/llvm-ar" "CARGO_TARGET_${upper}_LINKER=$ndk/bin/$target$least-clang"
export "BINDGEN_EXTRA_CLANG_ARGS_$under=--sysroot=$ndk/sysroot" ANDROID_NDK_HOME="${ndk%/toolchains*}" ANDROID_NDK_ROOT="${ndk%/toolchains*}"
# Android 15 has devices with larger pages of memory.
export "CARGO_TARGET_${upper}_RUSTFLAGS=-C link-arg=-Wl,-z,max-page-size=16384"
cargo build --locked --profile "$profile" --target "$target" -p readest-android ${FEATURES:+--features "$FEATURES"}
out=target/apk/$arch; rm -rf "$out"; mkdir -p "$out/classes" "$out/dex" "$out/lib/$abi"
python3 .github/onnx.py "$out/lib/$abi" "$abi"
cp licenses/onnxruntime-LICENSE "$out/"
"$ndk/bin/llvm-strip" -o "$out/lib/$abi/libreadest_android.so" "target/$target/$profile/libreadest_android.so"
# Its number has to grow with every build: ten minutes each. Before the Java, which knows the resources by numbers made here.
version=$(sed -n 's/^version = "\(.*\)"/\1/p' mobile/Cargo.toml | head -1)
# Only branch previews may install another build. Keep the channel inside the signed package.
manifest=mobile/AndroidManifest.xml
if [[ ${GITHUB_REPOSITORY:-} == codingD4vy/readest-native && ${GITHUB_REF_TYPE:-} == branch && ${GITHUB_REF_NAME:-} != main && ${GITHUB_REF_NAME:-} != android && ${GITHUB_REF_NAME:-} != astra/rc-031 ]]; then
    manifest="$out/AndroidManifest.xml"
    python3 - "$arch" > "$manifest" <<'PYTHON'
import base64, os, sys
branch = base64.b64encode(os.environ['GITHUB_REF_NAME'].encode()).decode()
identity = ':'.join(('preview', branch, os.environ['GITHUB_SHA'], os.environ['GITHUB_RUN_ID'], sys.argv[1]))
with open('mobile/AndroidManifest.xml') as source:
    print(source.read().replace('<application ', '<uses-permission android:name="android.permission.REQUEST_INSTALL_PACKAGES" />\n    <application ')
          .replace('</application>', f'    <meta-data android:name="readest.preview" android:value="{identity}" />\n    </application>'))
PYTHON
fi
"$tools/aapt2" compile --dir mobile/res -o "$out/res.zip"
"$tools/aapt2" link -o "$out/bare.apk" -I "$platform" --manifest "$manifest" --java "$out/r" --min-sdk-version $least --target-sdk-version 35 --version-code $(( $(date +%s) / 600 )) --version-name "$version" "$out/res.zip"
java=$(cargo metadata --format-version 1 --locked | python3 -c "import json,sys,os; print(next(os.path.dirname(p['manifest_path']) for p in json.load(sys.stdin)['packages'] if p['name']=='gpui-mobile'))")/src
# On a computer with only what runs Java, JAVAC can be "java -jar ecj.jar".
${JAVAC:-javac} -nowarn -proc:none -source 8 -target 8 -bootclasspath "$platform:$tools/core-lambda-stubs.jar" -d "$out/classes" "$java"/android/java/dev/gpui/mobile/{GpuiInputActivity,GpuiPathPicker,GpuiPlatformView}.java "$java"/packages/clipboard/java/dev/gpui/mobile/*.java mobile/java/com/readest/native_app/*.java "$out"/r/com/readest/native_app/R.java
"$tools/d8" --release --min-api $least --lib "$platform" --output "$out/dex" $(find "$out/classes" -name '*.class')
cp "$out/dex/classes.dex" "$out/"; (cd "$out" && python3 - classes.dex "lib/$abi/libreadest_android.so" "lib/$abi/libonnxruntime.so" onnxruntime-LICENSE) <<'P'
import sys, zipfile
with zipfile.ZipFile("bare.apk") as bare, zipfile.ZipFile("all.apk", "w", zipfile.ZIP_DEFLATED) as z:
    for entry in bare.infolist():
        data = bare.read(entry)
        if entry.filename == "AndroidManifest.xml":
            # Of what changes without the activity being made anew, "assetsPaths" has no name for aapt2 yet:
            # another wallpaper or theme of the system would end the app.
            named, all = [n.to_bytes(4, "little") for n in (0x5000FFFF, 0xD000FFFF)]
            assert data.count(named) == 1, "the manifest's configChanges are others than here"
            data = data.replace(named, all)
        z.writestr(entry, data)
    for name in sys.argv[1:]:
        z.write(name)
P
"$tools/zipalign" -f -p 4 "$out/all.apk" "$out/aligned.apk"
# Without a key of ours (mobile/key.sh), one for trying things.
key=${ANDROID_KEY:-$out/try.keystore}
export ANDROID_KEY_PASS=${ANDROID_KEY_PASS:-android}
[ -f "$key" ] || keytool -genkeypair -keystore "$key" -storepass:env ANDROID_KEY_PASS -alias readest -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=Readest Native" >/dev/null 2>&1
"$tools/apksigner" sign --ks "$key" --ks-pass env:ANDROID_KEY_PASS --out "target/readest-native-$arch.apk" "$out/aligned.apk"
ls -lh "target/readest-native-$arch.apk"

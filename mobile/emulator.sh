#!/bin/bash
# Runs the Android app on this computer (Linux, x86_64), in Google's own emulator:
#   bash emulator.sh [readest-native-android-x86_64.zip or an .apk]
# Without a file it takes the newest one in Downloads, or gets the last build with GitHub's `gh`, if that is signed in.
# Everything it needs goes in one folder, about 6 GB; delete that and it is all gone.
set -euo pipefail
home=${READEST_ANDROID:-$HOME/.local/share/readest-android}
export ANDROID_HOME=$home/sdk ANDROID_AVD_HOME=$home/devices ANDROID_USER_HOME=$home/user
image="system-images;android-34;google_apis;x86_64" app=com.readest.native_app
stop() { echo "$*" >&2; exit 1; }

for need in java curl unzip; do command -v $need >/dev/null || stop "This needs $need. On Arch or CachyOS: sudo pacman -S --needed jdk-openjdk curl unzip"; done
[ -w /dev/kvm ] || stop "The emulator needs /dev/kvm: turn on virtualization (SVM or VT-x) in the BIOS, or add yourself to the group kvm."

# The app first, so that nothing large is fetched for nothing.
apk=${1:-$(ls -t "$HOME"/Downloads/readest-native*x86_64*.{zip,apk} 2>/dev/null | head -1 || true)}
mkdir -p "$home/app" "$ANDROID_AVD_HOME" "$ANDROID_USER_HOME"
if [ -z "$apk" ]; then
    command -v gh >/dev/null && gh auth status >/dev/null 2>&1 || stop "Get readest-native-android-x86_64 from the last run at https://github.com/codingD4vy/readest-native/actions/workflows/android.yml into Downloads, and start this again."
    run=$(gh run list -R codingD4vy/readest-native -w Android -s success --limit 1 --json databaseId -q '.[0].databaseId')
    rm -f "$home"/app/*; gh run download "$run" -R codingD4vy/readest-native -n readest-native-android-x86_64 -D "$home/app"
    apk=$home/app/readest-native-x86_64.apk
elif [[ $apk == *.zip ]]; then
    rm -f "$home"/app/*; unzip -qo "$apk" -d "$home/app"; apk=$(ls "$home"/app/*.apk | head -1)
fi
echo "The app: $apk"

tools=$ANDROID_HOME/cmdline-tools/latest/bin
if [ ! -x "$tools/sdkmanager" ]; then
    echo "Getting Google's command line tools…"
    mkdir -p "$ANDROID_HOME/cmdline-tools"; curl -fL# -o "$home/tools.zip" https://dl.google.com/android/repository/commandlinetools-linux-11076708_latest.zip
    unzip -qo "$home/tools.zip" -d "$home"; rm -rf "$ANDROID_HOME/cmdline-tools/latest" "$home/tools.zip"; mv "$home/cmdline-tools" "$ANDROID_HOME/cmdline-tools/latest"
fi
# Google asks here whether you accept its licences.
[ -d "$ANDROID_HOME/system-images/android-34/google_apis/x86_64" ] && [ -x "$ANDROID_HOME/emulator/emulator" ] || "$tools/sdkmanager" --sdk_root="$ANDROID_HOME" platform-tools emulator "$image"
[ -d "$ANDROID_AVD_HOME/readest.avd" ] || echo no | "$tools/avdmanager" create avd -n readest -k "$image" -d pixel_6
conf=$ANDROID_AVD_HOME/readest.avd/config.ini
sed -i '/^hw.keyboard=/d' "$conf"; echo hw.keyboard=yes >>"$conf"

adb=$ANDROID_HOME/platform-tools/adb
if ! "$adb" devices | grep -q '^emulator-'; then
    echo "Starting the phone…"
    setsid "$ANDROID_HOME/emulator/emulator" -avd readest -no-boot-anim ${EMULATOR:--gpu host} >"$home/emulator.log" 2>&1 &
fi
phone=("$adb" -e)
timeout 300 "${phone[@]}" wait-for-device || stop "The phone didn't start: see $home/emulator.log"
until [ "$("${phone[@]}" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = 1 ]; do sleep 1; done
# Each build has a key of its own so far, which Android takes for another app's.
"${phone[@]}" install -r "$apk" || { "${phone[@]}" uninstall $app; "${phone[@]}" install "$apk"; }
"${phone[@]}" shell am start -n $app/dev.gpui.mobile.GpuiInputActivity
echo "It is running. What it says: $adb -e logcat -s readest"

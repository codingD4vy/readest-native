#!/bin/bash
# Opens the app on the device that adb has, and keeps what is seen and said: in target/seen.
cd "$(dirname "$0")/.."; out=target/seen; mkdir -p $out; app=com.readest.native_app
# A picture small enough for the run's log, where it can be read without downloading anything.
see() { adb exec-out screencap -p > "$out/$1.png"; convert "$out/$1.png" -resize 360x -quality 55 "$out/$1.jpg" && echo "SEEN $1 $(base64 -w0 "$out/$1.jpg") END"; }
adb install -r target/readest-native-x86_64.apk
adb shell settings put global hide_error_dialogs 1 # the slow machine makes the home screen look stuck
adb shell settings put secure immersive_mode_confirmations confirmed # no word on what full screen is
adb logcat -c
adb shell am start -W -n $app/.ReadestActivity | tee $out/start.txt
sleep 15; see 0-welcome
pid=$(adb shell pidof $app | tr -d '\r')
read -r wide high < <(adb shell wm size | sed 's/.*: //; s/x/ /' | tr -d '\r')
at() { adb shell input tap $((wide * $1 / 1000)) $((high * $2 / 1000)); sleep "${3:-3}"; }
# Something the system shows, by its text.
press() {
    adb shell uiautomator dump /sdcard/ui.xml >/dev/null; read -r a b c d < <(adb exec-out cat /sdcard/ui.xml | grep -o "text=\"$1\"[^>]*bounds=\"[^\"]*" | head -1 | grep -o '\[.*' | tr '[],' '   ')
    [ -n "$d" ] || return 1
    adb shell input tap $(((a + c) / 2)) $(((b + d) / 2)); sleep "${2:-3}"
}
# The clean Pixel 6 emulator starts on the welcome sheet. Keep the default appearance.
# A slow emulator may put a launcher ANR over the app. Dismiss only that system dialog.
if adb shell dumpsys window windows | grep -E 'mCurrentFocus=.*Application Not Responding: com.google.android.apps.nexuslauncher' >/dev/null; then
    press Wait || exit 1
fi
at 500 762; see 1-shelf
at 920 82; see 2-menu; adb shell input keyevent BACK; sleep 2
adb push core/tests/data/sample-alice.epub /sdcard/Download/ >/dev/null; adb shell am broadcast -a android.intent.action.MEDIA_SCANNER_SCAN_FILE -d file:///sdcard/Download/sample-alice.epub >/dev/null
at 500 677 5; see 3-picker
if ! press sample-alice.epub 6; then
    # The system picker may open on Recents before the new file is indexed.
    at 70 76; press Downloads && press sample-alice.epub 6 || { echo "Missing sample in picker"; exit 1; }
fi
see 4-imported
# On a busy runner the reader can still be blank after the file opens.
# Wait for the distinctive high ink coverage of the Alice cover before tapping.
at 170 220 2
for i in {1..20}; do
    adb exec-out screencap -p > "$out/5-book.png"
    ink=$(convert "$out/5-book.png" -gravity center -crop 90x80%+0+0 +repage -colorspace gray -threshold 60% -format '%[fx:1-mean]' info:) || exit 1
    if awk -v n="$ink" 'BEGIN { exit !(n > 0.06) }'; then break; fi
    sleep 1
done
echo "Cover ink fraction: $ink"
awk -v n="$ink" 'BEGIN { exit !(n > 0.06) }' || exit 1
see 5-book; at 850 500; at 850 500; see 6-turned; at 500 500; see 7-bars
adb shell input keyevent BACK; sleep 3; see 8-back
adb shell dumpsys meminfo $app | grep -E "TOTAL PSS|Native Heap:|Graphics:" | tee $out/memory.txt
adb logcat -d --pid="$pid" > $out/log.txt; grep -v "requestNetwork" $out/log.txt | cut -c1-260 | head -150
adb logcat -d -b crash | tail -40
[ -n "$(adb shell pidof $app)" ] || { echo "It isn't running any more."; adb logcat -d | grep -E " readest *:|AndroidRuntime|DEBUG  |lmkd|has died|Killing|(ActivityTaskManager|WindowManager|ActivityManager).*readest" | grep -v requestNetwork | cut -c1-260 | head -150; exit 1; }

# Ignore the clock and navigation bar. A live process can still be on the empty shelf.
changed() {
    local n region="90x80%+0+0" gravity=center
    if [ "${3:-}" = toolbar ]; then
        gravity=north
        region="90x5%+0+$((high / 20))"
    fi
    n=$(convert "$out/$1.png" "$out/$2.png" -gravity "$gravity" -crop "$region" +repage -compose difference -composite -colorspace gray -threshold 10% -format '%[fx:mean]' info:) || exit 1
    echo "Changed fraction $1 to $2: $n"
    awk -v n="$n" 'BEGIN { exit !(n > 0.005) }' || exit 1
}
changed 0-welcome 1-shelf
changed 1-shelf 2-menu
changed 1-shelf 4-imported
changed 4-imported 5-book
changed 5-book 6-turned
changed 6-turned 7-bars toolbar
changed 7-bars 8-back toolbar

#!/bin/bash
# Opens the app on the device that adb has, and keeps what is seen and said: in target/seen.
cd "$(dirname "$0")/.."; out=target/seen; mkdir -p $out; app=com.readest.native_app
# A picture small enough for the run's log, where it can be read without downloading anything.
see() { adb exec-out screencap -p > "$out/$1.png"; convert "$out/$1.png" -resize 360x -quality 55 "$out/$1.jpg" && echo "SEEN $1 $(base64 -w0 "$out/$1.jpg") END"; }
adb install -r target/readest-native-x86_64.apk
adb logcat -c
adb shell am start -W -n $app/dev.gpui.mobile.GpuiInputActivity | tee $out/start.txt
sleep 15; see 1-shelf
pid=$(adb shell pidof $app | tr -d '\r')
read -r wide high < <(adb shell wm size | sed 's/.*: //; s/x/ /' | tr -d '\r')
# The menu at the top right, then back.
adb shell input tap $((wide * 92 / 100)) $((high * 6 / 100)); sleep 3; see 2-menu
adb shell input keyevent BACK; sleep 2; see 3-back
adb shell dumpsys meminfo $app | grep -E "TOTAL PSS|Native Heap:|Graphics:" | tee $out/memory.txt
adb logcat -d --pid="$pid" > $out/log.txt; grep -v "requestNetwork" $out/log.txt | cut -c1-260 | head -150
adb logcat -d -b crash | tail -40
[ -n "$(adb shell pidof $app)" ] || { echo "It isn't running any more."; exit 1; }

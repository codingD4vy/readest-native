#!/bin/bash
# Opens the app on the device that adb has, and keeps what is seen and said: in target/seen.
cd "$(dirname "$0")/.."; out=target/seen; mkdir -p $out; app=com.readest.native_app
adb install -r target/readest-native-x86_64.apk
adb logcat -c
adb shell am start -W -n $app/dev.gpui.mobile.GpuiInputActivity | tee $out/start.txt
sleep 12; adb exec-out screencap -p > $out/1-shelf.png
adb shell dumpsys meminfo $app | grep -E "TOTAL|Native Heap|Graphics" > $out/memory.txt
adb shell pidof $app > $out/pid.txt || echo "It isn't running." | tee $out/pid.txt
adb logcat -d | grep -iE "gpui|readest|rust|panic|wgpu|vulkan|DEBUG  |AndroidRuntime" | tail -400 > $out/log.txt
tail -60 $out/log.txt; cat $out/memory.txt $out/pid.txt
grep -q '[0-9]' $out/pid.txt

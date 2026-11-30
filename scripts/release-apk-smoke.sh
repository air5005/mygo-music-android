#!/usr/bin/env bash
set -euo pipefail

app=io.github.air5005.mygomusic
activity="$app/dev.mygo.MyGoActivity"
launcher=android.intent.category.LEANBACK_LAUNCHER
mkdir -p qa

collect_logs() {
  adb shell dumpsys activity activities > qa/activities.txt || true
  adb logcat -d -t 2500 > qa/logcat.txt || true
}
trap collect_logs EXIT

adb shell getprop ro.build.version.sdk | tee qa/api.txt
adb shell getprop ro.product.cpu.abilist | tee qa/abis.txt
adb shell settings put global device_provisioned 1
adb shell settings put secure user_setup_complete 1
adb shell am force-stop com.google.android.tvlauncher
adb install release.apk | tee qa/install.txt
grep -qx Success <(tr -d '\r' < qa/install.txt)

adb shell cmd package resolve-activity --brief \
  -a android.intent.action.MAIN -c "$launcher" -p "$app" | tee qa/resolve-activity.txt
grep -Fq "$activity" qa/resolve-activity.txt
adb shell am start -W -a android.intent.action.MAIN -c "$launcher" -n "$activity" | tee qa/start.txt
grep -q 'Status: ok' qa/start.txt

check_foreground() {
  adb shell pidof "$app"
  adb shell dumpsys activity activities > qa/foreground.txt
  grep -E 'ResumedActivity.*io\.github\.air5005\.mygomusic/' qa/foreground.txt
}
capture() {
  local name="$1"
  adb exec-out screencap -p > "qa/$name.png"
  timeout 25s adb shell uiautomator dump "/sdcard/mygo-$name.xml"
  adb pull "/sdcard/mygo-$name.xml" "qa/$name.xml"
}

sleep 5
check_foreground
capture home

source_menu='(text|content-desc)="(Back|返回)"'
adb shell input dpad keyevent KEYCODE_DPAD_CENTER
sleep 2
capture first-center
if ! grep -Eq "$source_menu" qa/first-center.xml; then
  # Android may use the first key to give the surface keyboard focus.
  adb shell input dpad keyevent KEYCODE_DPAD_CENTER
  sleep 2
fi
capture sources
check_foreground
grep -Eq "$source_menu" qa/sources.xml
echo 'D-pad center opened the source selector'

sleep 35
capture default-sources
python3 - <<'PY' | tee qa/source-labels.txt
import xml.etree.ElementTree as ET

for node in ET.parse("qa/default-sources.xml").getroot().iter("node"):
    label = node.get("content-desc", "") or node.get("text", "")
    if label:
        print(label)
PY

adb shell input keyevent KEYCODE_BACK
sleep 2
check_foreground
capture back
if grep -Eq "$source_menu" qa/back.xml; then
  echo 'D-pad back did not close the source selector' >&2
  exit 1
fi
echo 'D-pad back returned to the app home screen'

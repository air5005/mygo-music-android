#!/usr/bin/env bash
set -euo pipefail

app=io.github.air5005.mygomusic
activity="$app/dev.mygo.MyGoActivity"
device="$1"
launcher=android.intent.category.LAUNCHER
if [[ "$device" == TV ]]; then
  launcher=android.intent.category.LEANBACK_LAUNCHER
fi
mkdir -p qa

collect_logs() {
  adb shell dumpsys activity activities > qa/activities.txt || true
  adb logcat -d -t 1800 > qa/logcat.txt || true
}
trap collect_logs EXIT

adb shell getprop ro.build.version.sdk | tee qa/api.txt
adb shell getprop ro.product.cpu.abilist | tee qa/abis.txt
adb shell settings put global device_provisioned 1
adb shell settings put secure user_setup_complete 1
if [[ "$device" == TV ]]; then
  adb shell am force-stop com.google.android.tvlauncher
fi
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
  local name="$1" marker="$2"
  for attempt in 1 2 3 4 5; do
    if timeout 20s adb shell uiautomator dump "/sdcard/mygo-$name.xml" &&
       adb pull "/sdcard/mygo-$name.xml" "qa/$name.xml" &&
       grep -q 'android.view.SurfaceView' "qa/$name.xml" && grep -Fq "$marker" "qa/$name.xml"; then
      adb exec-out screencap -p > "qa/$name.png"
      return 0
    fi
    sleep 3
  done
  adb exec-out screencap -p > "qa/$name.png"
  echo "Could not read a complete accessibility snapshot for $name" >&2
  return 1
}
tap_label() {
  local coords
  coords=$(python3 - "$1" "$2" <<'PY'
import re
import sys
import xml.etree.ElementTree as ET

for node in ET.parse("qa/" + sys.argv[1] + ".xml").getroot().iter("node"):
    if sys.argv[2] not in (node.get("text"), node.get("content-desc")):
        continue
    left, top, right, bottom = map(int, re.findall(r"\d+", node.get("bounds")))
    print((left + right) // 2, (top + bottom) // 2)
    break
else:
    sys.exit("Missing control: " + sys.argv[2])
PY
)
  read -r x y <<< "$coords"
  adb shell input tap "$x" "$y"
}

sleep 10
check_foreground
capture home 'Local Files'
if [[ "$device" == TV ]]; then
  adb shell input dpad keyevent KEYCODE_DPAD_CENTER
else
  tap_label home 'Local Files'
fi
sleep 2
capture sources 'Install from GitHub'
check_foreground
echo "$device opened the source selector"

sleep 30
capture source-list 'Install from GitHub'
python3 - <<'PY' | tee qa/source-labels.txt
import xml.etree.ElementTree as ET
for node in ET.parse("qa/source-list.xml").getroot().iter("node"):
    label = node.get("text", "") or node.get("content-desc", "")
    if label:
        print(label)
PY

adb shell input keyevent KEYCODE_BACK
sleep 2
check_foreground
capture back 'Library'
if grep -Fq 'Install from GitHub' qa/back.xml; then
  echo 'Back did not close the source selector' >&2
  exit 1
fi
echo "$device returned to the app home screen"

if [[ "$device" == phone ]]; then
  tap_label back Library
  sleep 2
  capture library 'No music found'
  grep -Eq '(text|content-desc)="(Back|返回)"' qa/library.xml
  echo 'Phone opened the Library tab'
fi

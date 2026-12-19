#!/usr/bin/env bash
# Build the release APK for an arm64 phone, install it over USB and start the
# app. Normally not needed: the app updates itself from GitHub releases
# (scripts/release.sh).
set -euo pipefail
cd "$(dirname "$0")/.."
. scripts/android-env.sh
apk=$(scripts/build-apk.sh)
adb install -r "$apk" | tail -1
adb shell am force-stop dev.finco.app
adb shell monkey -p dev.finco.app -c android.intent.category.LAUNCHER 1 > /dev/null 2>&1
echo "installed and started"

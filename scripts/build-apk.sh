#!/usr/bin/env bash
# Build the signed release APK and check it is fit to publish. Prints its path.
# Other targets for an emulator: build-apk.sh x86_64
set -euo pipefail
cd "$(dirname "$0")/../app"
. ../scripts/android-env.sh
die() { echo "$*" >&2; exit 1; }
android=src-tauri/gen/android
apk=$android/app/build/outputs/apk/universal/release/app-universal-release.apk
log=${TMPDIR:-/tmp}/finco-android-build.log
[ -f "$android/keystore.properties" ] || die "no $android/keystore.properties: the APK would be unsigned"
[ ! -e public/dev-data.json ] || die "public/dev-data.json would end up in the app: keep it at app/dev-data.json"
rm -f "$apk"
npx tauri android build --apk --target "${1:-aarch64}" > "$log" 2>&1 || {
  grep -E 'error|Error|e: ' "$log" | head -30 >&2; die "build failed, see $log"; }
# Only the app's own files may be built in.
extra=$(cd dist && find . -type f ! -path './assets/*.js' ! -path './assets/*.css' ! -name index.html ! -name favicon.svg)
[ -z "$extra" ] || die "unexpected files in the app: $extra"
signer=$("$ANDROID_HOME"/build-tools/36.0.0/apksigner verify --print-certs "$apk" | sed -n 's/.*certificate SHA-256 digest: //p')
# The app only updates to APKs signed with this key.
[ "$signer" = 83d2a32139c921f77ab4f9464ed1eee9acfa3cd576ccc3d6a2dac972a4eacff4 ] || die "signed with the wrong key: $signer"
realpath "$apk"

#!/usr/bin/env bash
# Publish a new version: scripts/release.sh 0.2.0 ["what changed"]
# Tests, bumps the version, builds the signed APK, then commits, tags, pushes
# and puts the APK on a GitHub release, where the phone app finds it.
set -euo pipefail
cd "$(dirname "$0")/.."
die() { echo "$*" >&2; exit 1; }
v=${1:-}
[[ $v =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "usage: scripts/release.sh 1.2.3 [notes]"
[ "$(git branch --show-current)" = main ] || die "not on main"
[ -z "$(git status --porcelain)" ] || die "commit your changes first"
git fetch -q --tags origin
[ -z "$(git log --oneline HEAD..origin/main)" ] || die "origin/main has newer commits: pull first"
! git rev-parse -q --verify "refs/tags/v$v" > /dev/null || die "v$v already exists"
old=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
[ "$(printf '%s\n%s\n' "$old" "$v" | sort -V | tail -1)" = "$v" ] || die "$v is older than $old"

trap 'echo "stopped; nothing was published. Undo the version bump with: git checkout ." >&2' ERR
sed -i "s/^version = \"$old\"/version = \"$v\"/" Cargo.toml
sed -i "s/\"version\": \"$old\"/\"version\": \"$v\"/" app/src-tauri/tauri.conf.json
sed -i "s/^pkgver=.*/pkgver=$v/" packaging/arch/PKGBUILD
(cd app && npm version "$v" --no-git-tag-version --allow-same-version > /dev/null)
cargo test -q --workspace --exclude finco-app
(cd app && npm run -s check)
apk=$(scripts/build-apk.sh)
out=$(mktemp -d)
cp "$apk" "$out/finco.apk" # the name the app downloads
trap - ERR

if [ -n "$(git status --porcelain)" ]; then git commit -qam "Release $v"; fi
git tag -a "v$v" -m "finco $v"
git push -q --atomic origin main "v$v"
gh release create "v$v" "$out/finco.apk" --verify-tag --latest --title "finco $v" --notes "${2:-finco $v for Android.}"
rm -r "$out"

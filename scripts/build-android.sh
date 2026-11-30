#!/usr/bin/env bash
set -euo pipefail

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
cd "$root"
case $(uname -s) in
  MINGW*|MSYS*) root=$(pwd -W) ;;
esac

framework="$root/.mygo/android-framework-v0.10.0"
patch="$root/patches/mygo-v0.10.0-android-tv.patch"
expected_commit=ebde9399baf2734b3361856a53f4036859973d1d
mkdir -p .mygo
if [[ ! -d "$framework/.git" ]]; then
  git clone --depth 1 --branch v0.10.0 https://github.com/egoist/mygo.git "$framework"
fi
if [[ $(git -C "$framework" rev-parse HEAD) != "$expected_commit" ]]; then
  echo "Unexpected MyGo revision in $framework" >&2
  exit 1
fi
if ! git -C "$framework" apply --reverse --check "$patch" 2>/dev/null; then
  git -C "$framework" apply "$patch"
fi

# Reuse the patched module without modifying the application's go.mod.
export GOWORK="$root/.mygo/go.work"
if [[ ! -f "$GOWORK" ]]; then
  (cd .mygo && go work init .. ./android-framework-v0.10.0)
fi

export MYGO_MUSIC_ANDROID=1
go tool mygo build -platform "${1:-android}"

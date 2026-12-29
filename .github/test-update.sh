#!/usr/bin/env bash
# Installs WPKeep, offers it a newer version, and checks that it updates itself.
# Uses a throwaway key and a web server on this computer.
set -euo pipefail

work=$(mktemp -d)
port=8765
old=0.1.0
new=0.1.1
server=
trap 'if [ -n "$server" ]; then kill "$server"; fi' EXIT

case "$(uname -s)" in
  Linux) system=linux bundle=appimage temp=${TMPDIR:-/tmp} ;;
  Darwin)
    system=macos bundle=app temp=${TMPDIR:-/tmp}
    # Tauri does not update an app that runs from a path with a link in it, and
    # the temporary folder of macOS is behind one.
    work=$(cd "$work" && pwd -P)
    ;;
  *) system=windows bundle=nsis temp=$(cygpath -u "$TEMP") work=$(cygpath -m "$work") ;;
esac
result="$temp/wpkeep-update-test.txt"

export TAURI_SIGNING_PRIVATE_KEY_PASSWORD=throwaway
npx tauri signer generate --ci -p throwaway -w "$work/key" >/dev/null
key=$(cat "$work/key")

build() { # <version> <output folder>
  jq -n --arg version "$1" --arg pubkey "$(cat "$work/key.pub")" \
    --arg endpoint "http://127.0.0.1:$port/latest.json" \
    '{version: $version, plugins: {updater: {pubkey: $pubkey, endpoints: [$endpoint],
      dangerousInsecureTransportProtocol: true}}}' >"$work/config.json"
  npm run tauri build -- --debug --bundles "$bundle" --features update-test \
    --config "$work/config.json"
  .github/release/collect.sh target/debug/bundle "$2" "$1"
  # Two versions would otherwise be there for the next build to confuse.
  rm -rf "target/debug/bundle/$bundle" target/debug/bundle/macos
}
build "$old" "$work/old"
build "$new" "$work/new"
echo "Faster connections" >"$work/notes.md"
TAURI_SIGNING_PRIVATE_KEY=$key .github/release/sign.sh \
  "$work/new" "$new" "http://127.0.0.1:$port" "$work/notes.md"

case "$system" in
  linux)
    app="$work/WPKeep.AppImage"
    cp "$work"/old/*.AppImage "$app"
    chmod +x "$app"
    ;;
  macos)
    tar -xzf "$work"/old/*.app.tar.gz -C "$work"
    app="$work/WPKeep.app/Contents/MacOS/wpkeep"
    ;;
  windows)
    "$work/old/WPKeep_${old}_windows-x64-setup.exe" //S
    app="$(cygpath -u "$LOCALAPPDATA")/WPKeep/wpkeep.exe"
    ;;
esac

python=$(command -v python3 || command -v python)
"$python" -m http.server "$port" --bind 127.0.0.1 --directory "$work/new" >"$work/server.log" 2>&1 &
server=$!
sleep 2

expect() { # <what> <pattern>
  rm -f "$result"
  "$app" || true
  # The updated copy starts by itself, after this one has closed.
  for _ in $(seq 90); do
    if [ -s "$result" ]; then break; fi
    sleep 1
  done
  local answer
  answer=$(cat "$result" 2>/dev/null || echo "no answer")
  echo "$1: $answer"
  # shellcheck disable=SC2254 # The second argument is a pattern.
  case "$answer" in
    $2) ;;
    *)
      echo "expected: $2" >&2
      cat "$work/server.log" >&2
      exit 1
      ;;
  esac
}

package=$(find "$work/new" -name 'WPKeep_*' ! -name '*.sig')
cp "$package" "$work/package"
cp "$work/new/latest.json" "$work/latest.json"

printf 'x' >>"$package"
expect "A changed package" "refused: *genuine*"
cp "$work/package" "$package"

jq '.version = "9.0.0"' "$work/latest.json" >"$work/new/latest.json"
expect "A package signed for another version" "refused: *genuine*"
cp "$work/latest.json" "$work/new/latest.json"

expect "A genuine update" "running $new"
expect "The updated app, opened again" "running $new"

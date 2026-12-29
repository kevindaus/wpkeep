#!/usr/bin/env bash
# Signs the packages in a folder and writes the latest.json that installed
# copies of WPKeep read. Needs the signing key in TAURI_SIGNING_PRIVATE_KEY and
# TAURI_SIGNING_PRIVATE_KEY_PASSWORD.
# Usage: sign.sh <folder> <version> <address of the folder> <notes file>
set -euo pipefail

folder=$1
version=$2
address=$3
notes=$4
manifest=$(jq -n --arg version "$version" --rawfile notes "$notes" \
  --arg date "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
  '{version: $version, notes: $notes, pub_date: $date, platforms: {}}')

add() { # <file ending> <platform>...
  local file="WPKeep_${version}_$1"
  shift
  # A test on one system has only that system's package.
  [ -f "$folder/$file" ] || return 0
  npx tauri signer sign --app-version "$version" "$folder/$file" >/dev/null
  for platform in "$@"; do
    manifest=$(jq --arg platform "$platform" --arg url "$address/$file" \
      --rawfile signature "$folder/$file.sig" \
      '.platforms[$platform] = {url: $url, signature: $signature}' <<<"$manifest")
  done
}

add linux-x64.AppImage linux-x86_64
add windows-x64-setup.exe windows-x86_64
add macos.app.tar.gz darwin-aarch64 darwin-x86_64

printf '%s\n' "$manifest" >"$folder/latest.json"

#!/usr/bin/env bash
# Checks every signature with the public key that installed copies hold, and
# that latest.json covers every system.
# Usage: verify.sh <folder>
set -euo pipefail

folder=$1
work=$(mktemp -d)
jq -r .plugins.updater.pubkey src-tauri/tauri.conf.json | base64 -d >"$work/key.pub"

for platform in linux-x86_64 windows-x86_64 darwin-aarch64 darwin-x86_64; do
  file=$(jq -er --arg platform "$platform" '.platforms[$platform].url | split("/") | last' \
    "$folder/latest.json")
  jq -r --arg platform "$platform" '.platforms[$platform].signature' "$folder/latest.json" |
    base64 -d >"$work/signature"
  minisign -V -p "$work/key.pub" -x "$work/signature" -m "$folder/$file"
done

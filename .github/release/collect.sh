#!/usr/bin/env bash
# Copies the packages that `tauri build` made into one folder.
# Usage: collect.sh <bundle folder> <output folder> <version>
set -euo pipefail

bundles=$1
output=$2
version=$3
mkdir -p "$output"

case "$(uname -s)" in
  Linux) cp "$bundles"/appimage/*.AppImage "$output/WPKeep_${version}_linux-x64.AppImage" ;;
  Darwin)
    # The first installation uses the disk image and updates use the archive.
    if [ -d "$bundles/dmg" ]; then
      cp "$bundles"/dmg/*.dmg "$output/WPKeep_${version}_macos.dmg"
    fi
    COPYFILE_DISABLE=1 tar -czf "$output/WPKeep_${version}_macos.app.tar.gz" \
      -C "$bundles/macos" WPKeep.app
    ;;
  *) cp "$bundles"/nsis/*-setup.exe "$output/WPKeep_${version}_windows-x64-setup.exe" ;;
esac

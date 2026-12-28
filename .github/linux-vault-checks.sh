#!/usr/bin/env bash
# Runs the vault tests against a real, throwaway Linux keyring: unlocked, then
# locked, then missing. Needs gnome-keyring and dbus-run-session.
set -euo pipefail

export XDG_DATA_HOME
XDG_DATA_HOME=$(mktemp -d)
trap 'rm -rf "$XDG_DATA_HOME"' EXIT

test=(cargo test -p wpkeep-infra --test os_vault --locked -- --ignored --exact)
"${test[@]}" --list >/dev/null

dbus-run-session -- bash -c '
  printf "passphrase\n" | gnome-keyring-daemon --unlock --components=secrets >/dev/null
  "$@"' _ "${test[@]}" the_real_vault_keeps_each_sites_key_apart

dbus-run-session -- bash -c '
  gnome-keyring-daemon --start --components=secrets >/dev/null
  "$@"' _ "${test[@]}" a_locked_vault_is_reported

DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent "${test[@]}" a_missing_vault_is_reported

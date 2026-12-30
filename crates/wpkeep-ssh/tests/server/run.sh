#!/usr/bin/env bash
# Runs the tests against real servers in containers. Needs Docker.
set -euo pipefail
cd "$(dirname "$0")/.."

test=(cargo test -p wpkeep-ssh --lib --locked real_server -- --ignored)
cargo test -p wpkeep-ssh --lib --locked --no-run

files=$(mktemp -d)
trap 'rm -rf "$files"' EXIT
cp keys/ed25519.pub server/* "$files"
releases=https://github.com/wp-cli/wp-cli/releases/download
curl -fsSL --remote-name-all --output-dir "$files" --parallel \
  "$releases/v3.0.1/wp-cli-3.0.1.phar" \
  "$releases/v2.10.0/wp-cli-2.10.0.phar" \
  "$releases/v2.8.1/wp-cli-2.8.1.phar"
curl -fsSL -o "$files/wordpress.tar.gz" https://github.com/WordPress/WordPress/archive/refs/tags/7.0.tar.gz
# WordPress is left out, because GitHub may pack it differently one day.
(cd "$files" && sha256sum --check --quiet checksums)

check() { # ubuntu wp-cli
  local image="wpkeep-test-server:$1" container
  docker build --progress plain --build-arg "UBUNTU=$1" --build-arg "WP_CLI=$2" \
    -t "$image" "$files" >"$files/$1.log" 2>&1 || { tail -40 "$files/$1.log"; return 1; }
  container=$(docker run --detach --rm --publish 127.0.0.1::22 --publish 127.0.0.1::23 "$image")
  # shellcheck disable=SC2064
  trap "docker stop --time 1 $container >/dev/null" EXIT
  local usual strict
  usual=$(docker port "$container" 22)
  strict=$(docker port "$container" 23)
  timeout 60 bash -c "until [[ \$(head -c 3 </dev/tcp/${usual/://}) == SSH ]]; do sleep 1; done" 2>/dev/null
  echo "Ubuntu $1 with WP-CLI $2"
  WPKEEP_TEST_SERVER=$usual WPKEEP_TEST_STRICT_SERVER=$strict WPKEEP_TEST_CONTAINER=$container "${test[@]}"
}

(check 24.04 3.0.1) & first=$!
(check 20.04 2.10.0) & second=$!
failed=0
wait "$first" || failed=1
wait "$second" || failed=1
exit "$failed"

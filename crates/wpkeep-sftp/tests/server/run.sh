#!/usr/bin/env bash
# Runs the tests against real servers in a container. Needs Docker.
set -euo pipefail
cd "$(dirname "$0")"

test=(cargo test -p wpkeep-sftp --test real_servers --locked)
"${test[@]}" --no-run

image=wpkeep-test-sftp
docker build --tag "$image" .
container=$(docker run --detach --rm --publish 127.0.0.1::22 --publish 127.0.0.1::23 "$image")
trap 'docker stop --time 1 "$container" >/dev/null' EXIT

for port in 22 23; do
  address=$(docker port "$container" "$port")
  timeout 60 bash -c "until [[ \$(head -c 3 </dev/tcp/${address/://}) == SSH ]]; do sleep 1; done" 2>/dev/null
  echo "The server on port $port"
  WPKEEP_TEST_SFTP=$address "${test[@]}" -- --ignored
done

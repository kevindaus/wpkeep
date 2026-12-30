#!/usr/bin/env bash
# Runs the agent on Apache and Nginx with several versions of PHP, and tests
# it. Needs Docker, openssl and curl.
set -euo pipefail
cd "$(dirname "$0")/../.."
agent=$(cd ../../agent && pwd)

# Every name is a version of PHP. "bare" lacks the sodium library.
kinds=(7.4 8.1 8.3 8.5 7.4-bare 8.5-bare)
nginx=nginx:1.28-alpine
apache=httpd:2.4-alpine

files=$(mktemp -d)
# The servers run as another user.
chmod 755 "$files"
network=wpkeep-agent-$$
containers=()
stop() {
  if ((${#containers[@]})); then docker rm --force "${containers[@]}" >/dev/null; fi
  docker network rm "$network" >/dev/null 2>&1 || true
  # PHP made some of these files, as another user.
  docker run --rm --volume "$files:/files" "$nginx" sh -c 'rm -rf /files/*'
  rm -rf "$files"
}
trap stop EXIT
start() { # name, and then what docker run takes
  local name=$1; shift
  docker run --detach --network "$network" --network-alias "$name" --volume "$files:/files:ro" "$@" >>"$files/started"
  containers+=("$(tail -1 "$files/started")")
}

cargo test -p wpkeep-agent --lib --locked --no-run &
building=$!
for image in "$nginx" "$apache" php:{7.4,8.1,8.3,8.5}-fpm; do docker pull --quiet "$image" >/dev/null & done
curl -fsSL https://github.com/WordPress/WordPress/archive/refs/tags/7.0.tar.gz |
  tar -xz -C "$files" --strip-components=2 WordPress-7.0/wp-includes/sodium_compat
wait "$building"
wait

openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 2 -subj /CN=localhost \
  -addext subjectAltName=DNS:localhost -addext basicConstraints=critical,CA:FALSE -keyout "$files/key.pem" -out "$files/cert.pem" 2>/dev/null
chmod 644 "$files/key.pem"

for kind in "${kinds[@]}"; do
  for server in nginx apache; do
    site=$files/$server/$kind
    mkdir -p "$site/wp-includes" "$site/agent/state"
    cp -r "$files/sodium_compat" "$site/wp-includes/"
    cp -r "$agent/agent.php" "$agent/.htaccess" "$agent/src" "$site/agent/"
    chmod 777 "$site/agent/state"
  done
done
docker run --rm --volume "$files:/files" --volume "$agent:/agent:ro" --volume "$PWD/tests/server:/server:ro" \
  php:8.5-fpm sh -c 'php /agent/tests/forbidden.php && php /server/settings.php /files/*/*/agent'

port=8100
{
  echo "worker_processes 2; events {} http { access_log off;"
  for kind in "${kinds[@]}"; do
    port=$((port + 1))
    cat <<NGINX
server {
  listen $port ssl;
  ssl_certificate /files/cert.pem;
  ssl_certificate_key /files/key.pem;
  root /files/nginx/$kind;
  location / { try_files \$uri =404; }
  location ~ \.php$ {
    try_files \$uri =404;
    include fastcgi_params;
    fastcgi_param SCRIPT_FILENAME \$document_root\$fastcgi_script_name;
    fastcgi_pass php$kind:9000;
  }
}
NGINX
  done
  # Without encryption, which the agent has to refuse.
  sed -n '/listen 8103 ssl/,/^}/p' "$files/nginx.conf" | sed '1i server {' | sed 's/8103 ssl/8100/; /ssl_/d'
  echo "}"
} >"$files/nginx.conf"
port=8100
{
  echo 'ServerName localhost
LoadModule mpm_event_module modules/mod_mpm_event.so
LoadModule unixd_module modules/mod_unixd.so
LoadModule authz_core_module modules/mod_authz_core.so
LoadModule proxy_module modules/mod_proxy.so
LoadModule proxy_fcgi_module modules/mod_proxy_fcgi.so
LoadModule socache_shmcb_module modules/mod_socache_shmcb.so
LoadModule ssl_module modules/mod_ssl.so
LoadModule mime_module modules/mod_mime.so
User www-data
Group www-data
ErrorLog /proc/self/fd/2
<Directory /files/apache>
  AllowOverride All
  Require all granted
</Directory>'
  for kind in "${kinds[@]}"; do
    port=$((port + 1))
    cat <<APACHE
Listen $port
<VirtualHost *:$port>
  SSLEngine on
  SSLCertificateFile /files/cert.pem
  SSLCertificateKeyFile /files/key.pem
  DocumentRoot /files/apache/$kind
  <FilesMatch \.php$>
    SetHandler "proxy:fcgi://php$kind:9000"
  </FilesMatch>
</VirtualHost>
APACHE
  done
} >"$files/httpd.conf"

docker network create "$network" >/dev/null
for kind in "${kinds[@]}"; do
  bare=()
  [[ $kind == *-bare ]] && bare=(--env PHP_INI_SCAN_DIR=/nowhere)
  # Only the state folders may be written to.
  mounts=()
  for server in nginx apache; do
    mounts+=(--volume "$files/$server/$kind/agent/state:/files/$server/$kind/agent/state")
  done
  start "php$kind" "${bare[@]}" "${mounts[@]}" "php:${kind%-bare}-fpm"
  docker run --rm "${bare[@]}" --volume "$agent:/agent:ro" --volume "$files:/files:ro" \
    --env "SITE=/files/nginx/$kind" "php:${kind%-bare}-fpm" php /agent/tests/vectors.php
done
ports=()
for ((i = 1; i <= ${#kinds[@]}; i++)); do ports+=(--publish "127.0.0.1::$((8100 + i))"); done
start nginx "${ports[@]}" --publish 127.0.0.1::8100 --volume "$files/nginx.conf:/etc/nginx/nginx.conf:ro" "$nginx"
start apache "${ports[@]}" --volume "$files/httpd.conf:/usr/local/apache2/conf/httpd.conf:ro" "$apache"

targets=
for server in nginx apache; do
  container=${containers[-1]}
  [[ $server == nginx ]] && container=${containers[-2]}
  for ((i = 1; i <= ${#kinds[@]}; i++)); do
    address=$(docker port "$container" "$((8100 + i))") || { docker logs "$container"; exit 1; }
    targets+="$server/${kinds[i - 1]}=https://localhost:${address##*:} "
    timeout 30 bash -c "until curl -fsk -o /dev/null https://$address/wp-includes/sodium_compat/LICENSE; do sleep 0.3; done"
  done
done

address=$(docker port "${containers[-2]}" 8100)
[[ $(curl -s -o /dev/null -w '%{http_code}' --data '{}' "http://$address/agent/agent.php") == 401 ]]
grep -q 'refused: not https' "$files/nginx/8.3/agent/state/log.php"

WPKEEP_AGENT_TARGETS=$targets WPKEEP_AGENT_FILES=$files \
  cargo test -p wpkeep-agent --lib --locked real_server -- --ignored

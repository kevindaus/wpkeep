#!/usr/bin/env bash
# Runs the agent on Apache and Nginx with several versions of PHP, and tests
# it. Needs Docker, openssl and curl.
set -euo pipefail
cd "$(dirname "$0")/../.."
here=$PWD
agent=$(cd ../../agent && pwd)

# Every name is a version of PHP. "bare" lacks the sodium library.
kinds=(7.4 8.1 8.3 8.5 7.4-bare 8.5-bare)
# The oldest WordPress that the agent supports, and the newest.
declare -A wordpress=([7.4]=6.0 [8.1]=6.0 [8.3]=7.2 [8.5]=7.2 [7.4-bare]=6.0 [8.5-bare]=7.2)
# These also get sites with problems.
with_problems=(nginx/8.3 apache/7.4)
nginx=nginx:1.28-alpine
apache=httpd:2.4-alpine
database=mariadb:11.8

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
  docker run --detach --network "$network" --network-alias "$name" --volume "$files:/files" "$@" >>"$files/started"
  containers+=("$(tail -1 "$files/started")")
}

cargo test -p wpkeep-agent --lib --locked --no-run &
jobs=($!)
background() { "$@" >"$files/log-${#jobs[@]}" 2>&1 & jobs+=($!); }
finish() {
  local job
  for job in "${jobs[@]}"; do wait "$job" || { tail -n 20 "$files"/log-*; return 1; }; done
  jobs=()
}
for image in "$nginx" "$apache" "$database"; do background docker pull --quiet "$image"; done
for version in 7.4 8.1 8.3 8.5; do
  background docker build --build-arg "PHP=$version" -t "wpkeep-agent-php:$version" tests/server
done
background docker build -f tests/server/ssh.Dockerfile -t wpkeep-agent-ssh ../wpkeep-ssh/tests/keys
background curl -fsSL -o "$files/wp.phar" https://github.com/wp-cli/wp-cli/releases/download/v3.0.1/wp-cli-3.0.1.phar
get_wordpress() { # version
  curl -fsSL "https://github.com/WordPress/WordPress/archive/refs/tags/$1.tar.gz" | tar -xz -C "$files"
  mv "$files/WordPress-$1" "$files/wordpress-$1"
  # One theme is enough.
  (cd "$files/wordpress-$1/wp-content/themes" && printf '%s\n' twenty* | sort | head -n -1 | xargs rm -r)
}
for version in 6.0 7.2; do background get_wordpress "$version"; done
finish
(cd "$files" && grep wp-cli-3.0.1 "$here/../wpkeep-ssh/tests/server/checksums" | sed 's/wp-cli-3.0.1/wp/' | sha256sum --check --quiet)

openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 2 -subj /CN=localhost \
  -addext subjectAltName=DNS:localhost -addext basicConstraints=critical,CA:FALSE -keyout "$files/key.pem" -out "$files/cert.pem" 2>/dev/null
chmod 644 "$files/key.pem"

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
start db --env MARIADB_ROOT_PASSWORD=wpkeep-fake-secret-password --env MARIADB_DATABASE=wp --tmpfs /var/lib/mysql "$database"
start maker --volume "$agent:/agent:ro" --volume "$here/tests/server:/server:ro" wpkeep-agent-php:8.3
maker=${containers[-1]}
# PHP may write beside the websites of Nginx only.
docker exec "$maker" sh -c 'chown -R www-data /files/wordpress-* && mkdir -m 755 /files/nginx /files/apache && chown www-data /files/nginx'
docker exec "$maker" php /agent/tests/forbidden.php
timeout 60 bash -c "until docker exec $maker php -r 'exit(@mysqli_connect(\"db\", \"root\", \"wpkeep-fake-secret-password\", \"wp\") ? 0 : 1);' >/dev/null 2>&1; do sleep 0.5; done"
for kind in "${kinds[@]}"; do
  for server in nginx apache; do
    background docker exec "$maker" bash /server/sites.sh usual "$server/$kind" "${wordpress[$kind]}"
  done
done
finish
for place in "${with_problems[@]}"; do
  background docker exec "$maker" bash /server/sites.sh states "$place" "${wordpress[${place#*/}]}"
done
finish
mkdir "$files/bare"
echo extension=mysqli >"$files/bare/mysqli.ini"

for kind in "${kinds[@]}"; do
  bare=()
  [[ $kind == *-bare ]] && bare=(--env PHP_INI_SCAN_DIR=/files/bare)
  start "php$kind" "${bare[@]}" "wpkeep-agent-php:${kind%-bare}"
  docker run --rm "${bare[@]}" --volume "$agent:/agent:ro" --volume "$files:/files:ro" \
    --env "SITE=/files/nginx/$kind" "wpkeep-agent-php:${kind%-bare}" php /agent/tests/vectors.php
done
start ssh --publish 127.0.0.1::22 wpkeep-agent-ssh
ssh=$(docker port "${containers[-1]}" 22)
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
    timeout 30 bash -c "until curl -fsk -o /dev/null https://$address/license.txt; do sleep 0.3; done"
  done
done

address=$(docker port "${containers[-2]}" 8100)
[[ $(curl -s -o /dev/null -w '%{http_code}' --data '{}' "http://$address/agent/agent.php") == 401 ]]
grep -q 'refused: not https' "$files/nginx/8.3/agent/state/agent-log.php"

WPKEEP_AGENT_TARGETS=$targets WPKEEP_AGENT_PROBLEMS=${with_problems[*]} WPKEEP_AGENT_SSH=$ssh WPKEEP_AGENT_FILES=$files \
  cargo test -p wpkeep-agent --lib --locked real_server -- --ignored

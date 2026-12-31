#!/usr/bin/env bash
# Prepares the account and the site that tests/real_servers.rs expects. Both
# servers show the account nothing but /srv/jail.
set -euo pipefail

password=wpkeep-fake-secret-password
useradd --home-dir / --no-create-home --shell /usr/sbin/nologin site
echo "site:$password" | chpasswd

# OpenSSH only accepts a folder that belongs to root.
jail=/srv/jail
site=$jail/www/public_html
mkdir -p "$site"/wp-content/{uploads,cache} "$site/wp-includes" "$jail/outside"
cat >"$site/wp-config.php" <<PHP
<?php
define( 'DB_NAME', 'shop' );
define( 'DB_USER', 'wp' );
define( 'DB_PASSWORD', '$password' );
define( 'DB_HOST', 'localhost' );
\$table_prefix = 'wp_';
PHP
echo '<?php' >"$site/wp-load.php"
printf "<?php\n\$wp_version = '7.0';\n" >"$site/wp-includes/version.php"
echo 'not for WPKeep' >"$jail/outside/secret.txt"
ln -s ../../outside "$site/out"
ln -s ../../outside/secret.txt "$site/secret"
ln -s wp-content/uploads "$site/media"
ln -s nowhere "$site/gone"
# One for each server, because the test deletes it.
ln -s nowhere "$site/wp-content/spare1"
ln -s nowhere "$site/wp-content/spare2"
: >"$site/wp-content/uploads/$(printf 'caf\351').txt"
: >"$site/wp-content/uploads/it's \"é\" 日本.txt"
touch "$site"/wp-content/cache/{1..3000}
head -c 100000000 /dev/urandom >"$site/wp-content/uploads/video.mp4"
(cd "$site/wp-content/uploads" && sha256sum video.mp4 | head -c 64 >../video.hash)
chown -R -h site: "$jail/www"
# The web server reads one file through its group, and owns another.
groupadd web
usermod --append --groups web site
echo '<?php // old' | tee "$site/index.php" >"$site/foreign.php"
chown site:web "$site/index.php"
chmod 640 "$site/index.php"
chown www-data: "$site/foreign.php"
mkdir "$site/wp-content/private"
chmod 700 "$site/wp-content/private"
chmod 640 "$site/wp-config.php"

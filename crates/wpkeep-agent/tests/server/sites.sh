#!/usr/bin/env bash
# Makes the WordPress sites that src/real_server_tests.rs expects. Runs in a
# container. Each argument is a server and a kind, such as nginx/8.3.
# The single quotes hold PHP.
# shellcheck disable=SC2016
set -euo pipefail
umask 022

wp() { php -d memory_limit=512M /files/wp.phar --allow-root "$@"; }

site() { # folder version
  local folder=/files/$1 version=$2 prefix
  prefix=$(tr -c 'a-z0-9\n' _ <<<"$1")_
  mkdir -p "$folder"
  # Links, because copies would take long. Nothing writes to these files.
  cp -al "/files/wordpress-$version/." "$folder"
  sed "s/database_name_here/wp/; s/username_here/root/; s/password_here/wpkeep-fake-secret-password/; s/localhost/db/; s/= 'wp_'/= '$prefix'/" \
    "$folder/wp-config-sample.php" >"$folder/wp-config.php"
  for agent in agent reader; do
    mkdir -p "$folder/$agent/state"
    cp -R /agent/agent.php /agent/.htaccess /agent/src "$folder/$agent/"
    chmod 777 "$folder/$agent/state"
  done
  pair "$1" https://none.test "$prefix"
}
prefix() { grep -oE "'[a-z0-9_]+_'" "/files/$1/wp-config.php" | tail -1 | tr -d "'"; }
pair() { php /server/settings.php "/files/$1" "$2" "${3:-$(prefix "$1")}"; } # folder home prefix
install() { # folder
  wp core install --path="/files/$1" --url="https://${1//[\/.]/-}.test" --title=Test --admin_user=admin \
    --admin_password=wpkeep-fake-secret-password --admin_email=a@example.com --skip-email >/dev/null
  pair "$1" "$(wp option get home --path="/files/$1")"
}
plugin() { # folder name code
  mkdir -p "/files/$1/wp-content/plugins/$2"
  printf '<?php\n/* Plugin Name: %s */\n%s\n' "$2" "$3" >"/files/$1/wp-content/plugins/$2/$2.php"
}
active() { plugin "$@"; wp option update active_plugins "[\"$2/$2.php\"]" --format=json --path="/files/$1" >/dev/null; }

# Leaves out what always.php prints.
unprinted() { sed 's/^printed by the site//; s/printed late$//'; }

usual() { # folder version
  site "$1" "$2"
  install "$1"
  # The tests put new agents here, as another user.
  chown www-data "/files/$1"
  chmod 777 "/files/$1"
  local content=/files/$1/wp-content
  plugin "$1" plain ''
  printf '<?php\n/*\nPlugin Name: Noisy, "the" <b>[one]</b> é\nVersion: 1.2\n*/\n' >"$content/plugins/noisy.php"
  mkdir -p "$content/mu-plugins" "$content/themes/child" "$content/themes/damaged"
  cat >"$content/mu-plugins/always.php" <<'PHP'
<?php
echo "printed by the site";
header("Set-Cookie: a=1");
register_shutdown_function(function () { echo "printed late"; });
add_action("init", function () {
    // What the site thinks the visitor asked for.
    $GLOBALS["asked"] = $_SERVER["REQUEST_METHOD"] . " " . $_SERVER["REQUEST_URI"] . count($_POST);
    if (!defined("WP_CLI") && $GLOBALS["asked"] !== "GET /0") {
        trigger_error("the request is visible", E_USER_ERROR);
    }
});
PHP
  parent=$(basename "$content"/themes/twenty*)
  printf '/*\nTheme Name: Child "é"\nTemplate: %s\nVersion: 1.5\n*/\n' "$parent" >"$content/themes/child/style.css"
  echo '/* Theme Name: Damaged */' >"$content/themes/damaged/style.css"
  wp plugin activate noisy --path="/files/$1" >/dev/null
  wp theme activate child --path="/files/$1" >/dev/null
  wp eval-file /server/notes.php --path="/files/$1" >/dev/null
  wp option update users_can_register 1 --path="/files/$1" >/dev/null
  wp option update default_role editor --path="/files/$1" >/dev/null
  wp option update blog_public 0 --path="/files/$1" >/dev/null
  wp cron event schedule wpkeep_late '2026-01-01 00:00:00' --path="/files/$1" >/dev/null
  # What WP-CLI says about the same site.
  mkdir -p "/files/expected/$1"
  local expected=/files/expected/$1
  wp option get home --path="/files/$1" | unprinted >"$expected/home"
  wp plugin list --skip-update-check --fields=file,title,version,status,update,update_version --format=json \
    --path="/files/$1" | unprinted >"$expected/plugins.json"
  wp theme list --skip-update-check --fields=name,title,version,status,update,update_version --format=json \
    --path="/files/$1" | unprinted >"$expected/themes.json"
  wp cron event list --fields=hook,time --format=json --path="/files/$1" | unprinted >"$expected/tasks.json"
}

states() { # folder version
  # Paired under another address, and with another database.
  site "$1/moved" "$2"
  install "$1/moved"
  pair "$1/moved" https://old.test
  site "$1/copied" "$2"
  install "$1/copied"
  pair "$1/copied" "$(wp option get home --path="/files/$1/copied")" old_
  local at
  for at in broken stops redirects memory syntax cached; do site "$1/$at" "$2"; install "$1/$at"; done
  active "$1/broken" boom 'missing_thing("wpkeep-fake-secret-password");'
  active "$1/stops" boom 'add_action("init", function () { exit("bye"); });'
  active "$1/redirects" boom 'add_action("init", function () { wp_redirect("https://example.com/"); exit; });'
  active "$1/memory" boom '$a = []; while (true) { $a[] = str_repeat("x", 100000); }'
  active "$1/syntax" boom 'if (;'
  sed -i "2i define('WP_CACHE', true);" "/files/$1/cached/wp-config.php"
  echo '<?php echo "a cached page"; exit;' >"/files/$1/cached/wp-content/advanced-cache.php"
  echo '<?php $upgrading = time();' >"/files/$1/cached/.maintenance"

  site "$1/debug" "$2"
  install "$1/debug"
  sed -i "2i define('WP_DEBUG', true); define('WP_DEBUG_LOG', true); define('DISABLE_WP_CRON', true);" \
    "/files/$1/debug/wp-config.php"
  sed -i "/define( 'WP_DEBUG', false )/d" "/files/$1/debug/wp-config.php"

  site "$1/always" "$2"
  install "$1/always"
  mkdir -p "/files/$1/always/wp-content/mu-plugins"
  printf '<?php\nfunction start($password) { throw new Exception($password); }\nstart("wpkeep-fake-secret-password");\n' \
    >"/files/$1/always/wp-content/mu-plugins/start.php"

  site "$1/password" "$2"
  sed -i 's/wpkeep-fake-secret-password/wrong/' "/files/$1/password/wp-config.php"
  site "$1/tables" "$2"
  site "$1/config" "$2"
  rm "/files/$1/config/wp-config.php"

  site "$1/network" "$2"
  wp core multisite-install --path="/files/$1/network" --url=https://network.test --title=Test --admin_user=admin \
    --admin_password=wpkeep-fake-secret-password --admin_email=a@example.com --skip-email >/dev/null
  pair "$1/network" "$(wp option get home --path="/files/$1/network" --url=https://network.test)"
  # The tests can only connect to "localhost".
  sed -i "2i if (!defined('WP_CLI')) { \$_SERVER['HTTP_HOST'] = 'network.test'; }" "/files/$1/network/wp-config.php"
  plugin "$1/network" plain ''
  wp plugin activate plain --network --path="/files/$1/network" >/dev/null
}

"$@"

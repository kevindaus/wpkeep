#!/usr/bin/env bash
# Prepares the accounts and sites that src/real_server_tests.rs expects.
set -euo pipefail

password=wpkeep-fake-secret-password
mkdir /opt/wordpress
# One theme is enough, because every site here is a copy.
tar -xzf /opt/wordpress.tar.gz --strip-components=1 -C /opt/wordpress
find /opt/wordpress/wp-content/themes -mindepth 1 -maxdepth 1 -type d ! -name twentytwentyfive -exec rm -r {} +
for user in site other files; do
  useradd --create-home --shell /bin/bash "$user"
  echo "$user:$password" | chpasswd
  chmod 700 "/home/$user"
done
for home in /root /home/site /home/other; do
  mkdir -p "$home/.ssh"
  cp /opt/ed25519.pub "$home/.ssh/authorized_keys"
  chown -R --reference="$home" "$home/.ssh"
  chmod -R go= "$home/.ssh"
done
# Many servers greet every login, even one that only runs a command.
sed -i '1i echo "WELCOME [to] \\"this\\" {server}"' /home/site/.bashrc

mkdir -p /run/mysqld && chown mysql /run/mysqld
mysqld_safe --skip-networking >/dev/null 2>&1 &
timeout 60 bash -c 'until mysqladmin ping >/dev/null 2>&1; do sleep 1; done'
mysql -e "CREATE USER wp@localhost IDENTIFIED BY '$password'; GRANT ALL ON *.* TO wp@localhost;"

# The folder's name would run a command if quoting failed.
tricky="/home/site/it's \$(touch \$HOME/injected) a site"
wp_as() { local user=$1; shift; runuser -u "$user" -- env HOME=/nonexistent wp "$@"; }
new_site() { # owner folder name
  mkdir -p "$2"
  cp -r /opt/wordpress/. "$2"
  sed "s/database_name_here/$3/; s/username_here/wp/; s/password_here/$password/" \
    "$2/wp-config-sample.php" >"$2/wp-config.php"
  chown -R "$1:" "$2"
  mysql -e "CREATE DATABASE $3"
}
install=(--title=Test --admin_user=admin "--admin_password=$password" --admin_email=a@example.com --skip-email)

new_site site "$tricky" tricky
wp_as site core install "--path=$tricky" --url=https://tricky.test "${install[@]}"
mkdir -p "$tricky/wp-content/plugins/noisy" "$tricky/wp-content/mu-plugins"
printf '<?php\n/* Plugin Name: Noisy, "the" <b>[one]</b> */\n' >"$tricky/wp-content/plugins/noisy/noisy.php"
printf '<?php\n/* Plugin Name: Always on */\necho "[] {\\"php_version\\":1} \\"hello\\" ";\n' \
  >"$tricky/wp-content/mu-plugins/always.php"
# WP-CLI runs this if it starts in the site's folder.
printf 'require:\n  - trap.php\n' >"$tricky/wp-cli.yml"
printf '<?php touch("/home/site/trapped");\n' >"$tricky/trap.php"
# A theme that builds on another one.
parent=$(basename "$(find "$tricky/wp-content/themes" -mindepth 1 -maxdepth 1 -type d | sort | head -1)")
mkdir "$tricky/wp-content/themes/noisy-child"
printf '/*\nTheme Name: Noisy "child" [1]\nTemplate: %s\nVersion: 1.5\n*/\n' "$parent" \
  >"$tricky/wp-content/themes/noisy-child/style.css"
chown -R site: "$tricky"
wp_as site plugin activate "--path=$tricky" noisy
wp_as site theme activate "--path=$tricky" noisy-child

new_site other /home/other/www network
wp_as other core multisite-install --path=/home/other/www --url=https://network.test "${install[@]}"

new_site site /home/site/broken broken
wp_as site config set DB_PASSWORD wrong --path=/home/site/broken

new_site site /home/site/slow slow
wp_as site core install --path=/home/site/slow --url=https://slow.test "${install[@]}"
mkdir -p /home/site/slow/wp-content/mu-plugins
printf '<?php\nif (in_array("plugin", $GLOBALS["argv"], true)) { sleep(300); }\n' \
  >/home/site/slow/wp-content/mu-plugins/slow.php

# Some hosts load a part of the settings by name alone. Kept apart from the
# folder with a wp-cli.yml, where WP-CLI starts elsewhere.
cp -r /home/site/slow /home/site/relative
rm /home/site/relative/wp-content/mu-plugins/slow.php
sed -i "2i require 'wp-salt.php';" /home/site/relative/wp-config.php
echo '<?php' >/home/site/relative/wp-salt.php
chown -R site: /home/site/relative

cp -r /home/site/slow /home/site/crash
printf '<?php\nfunction start($password) { missing_extension($password); }\nstart("%s");\n' "$password" \
  >/home/site/crash/wp-content/mu-plugins/slow.php
chown -R site: /home/site/crash

cp -r /home/site/slow /srv/roots
chown -R root: /srv/roots
mkdir /home/site/empty

# Nothing runs the tasks of this site, and it has its home page elsewhere.
new_site site /home/site/late late
wp_as site core install --path=/home/site/late --url=https://late.test "${install[@]}"
wp_as site option update siteurl https://late.test/wp --path=/home/site/late
wp_as site config set DISABLE_WP_CRON true --raw --path=/home/site/late
wp_as site cron event schedule wpkeep_late "now -1 hour" --path=/home/site/late

# One of its tasks crashes, and only a plugin knows them.
new_site site /home/site/cron cron
wp_as site core install --path=/home/site/cron --url=https://cron.test "${install[@]}"
mkdir -p /home/site/cron/wp-content/plugins/tasks
echo '<?php /* Plugin Name: Tasks */ add_action("wpkeep_crash", function () { missing_in_task(); });' \
  >/home/site/cron/wp-content/plugins/tasks/tasks.php
chown -R site: /home/site/cron
wp_as site plugin activate tasks --path=/home/site/cron
wp_as site cron event schedule wpkeep_first "now -3 hours" --path=/home/site/cron
wp_as site cron event schedule wpkeep_crash "now -2 hours" --path=/home/site/cron
wp_as site cron event schedule wpkeep_last "now -1 hour" --path=/home/site/cron

# Everything that WPKeep finds in a site's settings is wrong here.
new_site site /home/site/unwell unwell
wp_as site core install --path=/home/site/unwell --url=http://unwell.test "${install[@]}"
wp_as site config set WP_DEBUG true --raw --path=/home/site/unwell
wp_as site config set WP_DEBUG_LOG true --raw --path=/home/site/unwell
wp_as site option update users_can_register 1 --path=/home/site/unwell
wp_as site option update default_role administrator --path=/home/site/unwell
wp_as site option update blog_public 0 --path=/home/site/unwell
wp_as site cron event schedule wpkeep_late "now -2 hours" --path=/home/site/unwell
# A site stores some things when it starts for the first time.
wp_as site option get home --path=/home/site/unwell

# Sites that the tests change.
plugin() { # name code
  mkdir -p "$plugins/$1"
  printf '<?php\n/* Plugin Name: %s */\n%s\n' "$1" "$2" >"$plugins/$1/$1.php"
}
for name in switch lost; do
  folder=/home/site/$name
  plugins=$folder/wp-content/plugins
  new_site site "$folder" "$name"
  wp_as site core install "--path=$folder" "--url=https://$name.test" "${install[@]}"
  plugin plain 'register_activation_hook(__FILE__, fn() => update_option("plain", "on"));
register_deactivation_hook(__FILE__, fn() => update_option("plain", "off"));'
  # Refuses to start without another plugin that comes later in the alphabet.
  plugin addon 'register_activation_hook(__FILE__, function () { needed_by_addon(); });'
  plugin zbase 'function needed_by_addon() {}'
  plugin fatal 'missing_at_once();'
  # Switches on without a problem, and breaks every start after that.
  plugin breaks 'add_action("init", function () { missing_later(); });'
  plugin quits 'add_action("init", function () { exit(0); });'
  plugin slow 'register_activation_hook(__FILE__, function () { echo "working"; sleep(8); echo "done"; });'
  mkdir "$folder/wp-content/themes/broken-theme"
  printf '/*\nTheme Name: Broken\n*/\n' >"$folder/wp-content/themes/broken-theme/style.css"
  touch "$folder/wp-content/themes/broken-theme/index.php"
  echo '<?php add_action("init", function () { missing_in_theme(); });' \
    >"$folder/wp-content/themes/broken-theme/functions.php"
  chown -R site: "$folder"
done

# Sites with updates. They come from the site itself instead of WordPress.org.
for user in site root; do
  folder=/home/site/updates-$user
  plugins=$folder/wp-content/plugins
  new_site site "$folder" "updates_$user"
  wp_as site core install "--path=$folder" "--url=https://updates-$user.test" "${install[@]}"
  for name in good slow breaks missing; do
    mkdir -p "/opt/new-$user/$name"
    code=
    [[ $name == breaks ]] && code='add_action("init", function () { missing_in_new_version(); });'
    printf '<?php\n/*\nPlugin Name: %s\nVersion: 2.0\n*/\n%s\n' "$name" "$code" >"/opt/new-$user/$name/$name.php"
    mkdir "$plugins/$name"
    printf '<?php\n/*\nPlugin Name: %s\nVersion: 1.0\n*/\n' "$name" >"$plugins/$name/$name.php"
  done
  mkdir -p "/opt/new-$user/look" "$folder/wp-content/themes/look"
  for place in "1.0 $folder/wp-content/themes" "2.0 /opt/new-$user"; do
    printf '/*\nTheme Name: Look\nVersion: %s\n*/\n' "${place%% *}" >"${place#* }/look/style.css"
    touch "${place#* }/look/index.php"
  done
  # Two new versions of WordPress, with only the files that an update needs.
  for version in 7.0.9 7.9; do
    new=/opt/new-$user/wordpress-$version/wordpress
    mkdir -p "$new/wp-includes" "$new/wp-admin/includes" "$new/wp-content"
    cp /opt/wordpress/readme.html "$new"
    cp /opt/wordpress/wp-admin/includes/update-core.php "$new/wp-admin/includes"
    sed "s/^\$wp_version = .*/\$wp_version = '$version';/; s/^\$wp_db_version = .*/\$wp_db_version = 99999;/" \
      /opt/wordpress/wp-includes/version.php >"$new/wp-includes/version.php"
  done
  sed -i "s/^\$required_php_version = .*/\$required_php_version = '99.0';/" "$new/wp-includes/version.php"
  cat >"$folder/wp-content/mu-plugins.php" <<'PHP'
<?php
add_filter("pre_http_request", function ($answer, $request, $url) {
    if (str_contains($url, "api.wordpress.org/core/version-check")) {
        $offers = [];
        foreach (["7.9" => "upgrade", "7.0.9" => "autoupdate"] as $version => $response) {
            if (version_compare(get_bloginfo("version"), $version, "<")) {
                $offers[] = ["response" => $response, "download" => "", "locale" => "en_US",
                    "packages" => ["full" => "http://127.0.0.1:9/$version.zip"],
                    "current" => $version, "version" => $version];
            }
        }
        return ["headers" => [], "body" => json_encode(["offers" => $offers, "translations" => []]),
            "response" => ["code" => 200, "message" => "OK"], "cookies" => [], "filename" => null];
    }
    if (!preg_match("#api.wordpress.org/(plugins|themes)/update-check#", $url, $found)) {
        return $answer;
    }
    $new = [];
    foreach ($found[1] === "themes" ? ["look"] : ["good", "slow", "breaks", "missing"] as $name) {
        $key = $found[1] === "themes" ? $name : "$name/$name.php";
        $has = json_decode($request["body"][$found[1]], true)[$found[1]][$key]["Version"] ?? "2.0";
        if ($has === "2.0") {
            continue;
        }
        $new[$key] = ["slug" => $name, "plugin" => $key, "theme" => $key, "new_version" => "2.0",
            "url" => "", "package" => "http://127.0.0.1:9/$name.zip"];
    }
    $body = json_encode([$found[1] => $new, "translations" => [], "no_update" => []]);
    return ["headers" => [], "body" => $body, "response" => ["code" => 200, "message" => "OK"],
        "cookies" => [], "filename" => null];
}, 10, 3);
add_filter("upgrader_pre_download", function ($answer, $package) {
    $name = basename($package, ".zip");
    if ($name === "missing") {
        return $answer;
    }
    if ($name === "slow") {
        echo "downloading";
        sleep(8);
    }
    require_once ABSPATH . "wp-admin/includes/class-pclzip.php";
    $file = wp_tempnam($name);
    $new = "/opt/new-" . basename(ABSPATH, "/");
    $new = str_replace("new-updates-", "new-", $new);
    if (preg_match("#wordpress-([0-9.]+)#", $name, $found)) {
        // The address may also carry a language.
        $name = rtrim($found[0], ".");
        $new = "$new/$name";
        $name = "wordpress";
    }
    (new PclZip($file))->create("$new/$name", PCLZIP_OPT_REMOVE_PATH, $new);
    return $file;
}, 10, 2);
PHP
  mkdir -p "$folder/wp-content/mu-plugins"
  mv "$folder/wp-content/mu-plugins.php" "$folder/wp-content/mu-plugins/updates.php"
  chown -R site: "$folder"
  wp_as site plugin activate "--path=$folder" good slow breaks missing
  wp_as site plugin list "--path=$folder"
  # What WordPress notes after asking WordPress.org.
  wp_as site eval "--path=$folder" 'set_site_transient("update_core", (object) [
    "updates" => [(object) ["response" => "upgrade", "current" => "7.0.9", "version" => "7.0.9"],
      (object) ["response" => "autoupdate", "current" => "7.0.8", "version" => "7.0.8"]],
    "last_checked" => time(), "version_checked" => get_bloginfo("version"), "translations" => []]);'
  wp_as site theme list "--path=$folder"
done

# Sites to back up and restore, with what makes copying hard. Their uploads are
# a link to another folder, as on servers that keep them apart from the code.
for name in copied back_site back_root back_everything back_fails back_cut; do
  copied=/home/site/$name
  shared=/home/site/shared-$name
  new_site site "$copied" "$name"
  wp_as site core install "--path=$copied" "--url=https://${name/_/-}.test" "${install[@]}"
  content=$copied/wp-content
  mkdir -p "$content/cache" "$content/plugins/linked" "$content/mu-plugins" "$shared/2026"
  mkdir "$content/an empty folder"
  echo 'can be made again' >"$content/cache/page.html"
  printf '<?php echo "Printed by the site. ";\n' >"$content/mu-plugins/noisy.php"
  printf 'a\n' >"$content/plugins/linked/one.txt"
  ln "$content/plugins/linked/one.txt" "$content/plugins/linked/two.txt"
  printf 'é' >"$content/it's \"é\" \$(id) 日本.txt"
  printf 'long' >"$content/plugins/linked/$(printf 'long%.0s' {1..50}).txt"
  head -c 9000000 /dev/urandom >"$shared/2026/photo.jpg"
  : >"$shared/2026/empty.txt"
  rm -r "$content/uploads"
  ln -s "$shared" "$content/uploads"
  chown -R -h site: "$copied" "$shared"
  # It prints as well, and before the dump begins.
  echo 'echo "Settings loaded. ";' >>"$copied/wp-config.php"
  mysql "$name" <<'SQL'
CREATE TABLE plugin_data (id INT PRIMARY KEY, raw VARBINARY(300), words TEXT) CHARACTER SET utf8mb4;
INSERT INTO plugin_data VALUES
  (1, UNHEX('00FF0A0D275C1A80'), 'Ünï 日本 😀 \'quoted\' \\ -- Dump completed'),
  (2, NULL, 'two\nlines\n-- Dump completed\n');
INSERT INTO plugin_data SELECT seq + 10, UNHEX(SHA2(seq, 256)), REPEAT('row ', 500) FROM seq_1_to_3000;
SQL
done
# Each step takes long enough to be interrupted.
echo 'sleep(2);' >>/home/site/back_cut/wp-config.php
# The site's owner can't move this one.
mkdir "/home/site/back_fails/wp-content/zz of root"

# This one is compared with its copy, so it must stay as it is. Starting
# WordPress would also start its overdue tasks, and note that in the database.
wp_as site config set DISABLE_WP_CRON true --raw --path=/home/site/copied

# One of its files belongs to somebody else.
hidden=/home/site/hidden
new_site site "$hidden" hidden
wp_as site core install "--path=$hidden" --url=https://hidden.test "${install[@]}"
echo secret >"$hidden/wp-content/hidden.txt"
chown root: "$hidden/wp-content/hidden.txt"
chmod 600 "$hidden/wp-content/hidden.txt"

# Empty sites to restore to.
for name in site root everything; do
  new_site site "/home/site/restored-$name" "restored_$name"
done

mysqladmin shutdown

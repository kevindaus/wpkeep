#!/usr/bin/env bash
# Puts /opt/NAME.zip into the empty site restored-NAME by hand, and fails
# unless that site then has the same database and files as the original.
set -euo pipefail
name=$1
original=/home/site/copied
site=/home/site/restored-$name
database=restored_$name
files=$(mktemp -d)
LC_ALL=C.UTF-8 unzip -q "/opt/$name.zip" -d "$files"

[[ $(mysql -N -e "SELECT count(*) FROM information_schema.tables WHERE table_schema = '$database'") == 0 ]]
mysql "$database" <"$files/database.sql"
# WordPress notes there when it last started its scheduled tasks. It can do so
# again between the backup and this check.
dump() {
  mysqldump --skip-comments --hex-blob --order-by-primary --skip-extended-insert "$1" |
    grep -v "'_transient_doing_cron'"
}
diff <(dump copied) <(dump "$database")

if [[ $name == everything ]]; then
  # The copy of the whole folder, with the settings of the empty site.
  cp "$site/wp-config.php" /opt/settings.php
  rm -rf "$site"
  mv "$files/files" "$site"
  diff "$original/wp-config.php" "$site/wp-config.php"
  diff -r --exclude=cache --exclude=wp-config.php "$original" "$site"
  cp /opt/settings.php "$site/wp-config.php"
else
  rm -rf "$site/wp-content"
  mv "$files/files/wp-content" "$site/wp-content"
  diff -r --exclude=cache "$original/wp-content" "$site/wp-content"
fi
[[ ! -e $site/wp-content/cache ]]
chown -R site: "$site"

# WordPress itself accepts it.
home=$(runuser -u site -- wp option get home "--path=$site")
[[ $home == *https://copied.test ]]
echo "restored $name"

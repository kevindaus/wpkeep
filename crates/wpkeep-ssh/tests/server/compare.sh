#!/usr/bin/env bash
# Remembers how a site is, damages it, or fails unless it is as remembered.
set -euo pipefail
does=$1 name=$2
site=/home/site/$name
shared=/home/site/shared-$name
content=$site/wp-content

look() {
  # What WordPress notes for itself while it runs doesn't count.
  mysqldump --skip-comments --hex-blob --order-by-primary --skip-extended-insert "$name" |
    grep -v "_transient_\|'cron'" || true
  find "$site" "$shared" -type f -exec sha256sum {} + | sort
  find "$site" "$shared" -printf '%P %y %m %u %l\n' | sort
}

case $does in
  remember) look >"/opt/$name.look" ;;
  damage)
    mysql "$name" -e "DROP TABLE plugin_data; UPDATE wp_options SET option_value = 'hacked' WHERE option_name = 'blogname'; DELETE FROM wp_users"
    rm -r "$content/plugins/linked" "$content/an empty folder" "$shared/2026/photo.jpg"
    echo '<?php // evil' >"$content/mu-plugins/evil.php"
    echo evil >"$shared/2026/added.php"
    echo evil >"$content/.hidden"
    [[ $name != back_everything ]] || { rm -r "$site/wp-admin/images"; echo evil >"$site/.extra"; }
    chown -h site: "$content/mu-plugins/evil.php" "$shared/2026/added.php" "$content/.hidden"
    ;;
  same)
    diff "/opt/$name.look" <(look) | head -40
    [[ $(find "$site" "$shared" -name '.wpkeep-*' -o -name .maintenance) == '' ]]
    ;;
esac

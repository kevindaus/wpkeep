# Puts a site back. It runs on the server from start to end, also when the
# connection breaks, and undoes everything if a step fails.
#
# Arguments: WP-CLI, the site's folder, the name of the restore's own folders,
# and the folder whose own folder has the database. Then come the folders to put
# back. Each starts with "/" and is followed by what stays in it as it is.
#
# In each folder, the restore's own folder has these: `new` with the files to
# put in, `old` with those taken out, and `spare` with what an undo takes out.
#
# The exit codes are in restore.rs. From 30 on, something could not be undone.
wp_cli=$1 site=$2 name=$3 home=$4/.wpkeep-restore-$3
shift 4

# WordPress must not start its scheduled tasks here. See NO_CRON in
# wordpress.rs.
in_wordpress() {
  "$wp_cli" "--path=$site" --skip-packages --skip-plugins --skip-themes \
    '--exec=WP_CLI::add_wp_hook("muplugins_loaded", function () { remove_action("init", "wp_cron"); });' "$@"
}

# Moves everything in $1 to $2, except what belongs to the restore.
move_all() {
  for entry in "$1"/* "$1"/.*; do
    [ -e "$entry" ] || [ -L "$entry" ] || continue
    case ${entry##*/} in
      . | .. | .wpkeep-* | .maintenance) continue ;;
    esac
    mv -f -- "$entry" "$2/" || return 1
  done
}

# Moves what $3 describes from $1 to the same place in $2.
move_kept() {
  [ -d "$1" ] || return 0
  (cd -- "$1" && find . -path "./$3" -prune -exec sh -c '
    to=$1
    shift
    for one; do
      [ ! -e "$to/$one" ] && [ ! -L "$to/$one" ] || exit 1
      mkdir -p -- "$to/${one%/*}" && mv -f -- "$one" "$to/$one" || exit 1
    done' sh "$2" {} +)
}

put_files() {
  for word; do
    case $word in
      /*)
        folder=$word own=$word/.wpkeep-restore-$name
        mkdir "$own/old" && move_all "$folder" "$own/old" || return 1
        : >"$own/emptied" && move_all "$own/new" "$folder" || return 1
        ;;
      *) move_kept "$own/old" "$folder" "$word" || return 1 ;;
    esac
  done
}

undo_files() {
  for word; do
    case $word in
      /*)
        folder=$word own=$word/.wpkeep-restore-$name
        [ -d "$own/old" ] || continue
        if [ -e "$own/emptied" ]; then
          mkdir "$own/spare" && move_all "$folder" "$own/spare" || return 1
        fi
        move_all "$own/old" "$folder" || return 1
        ;;
      *) move_kept "$own/spare" "$folder" "$word" || return 1 ;;
    esac
  done
}

# Ends with the site open to visitors. What is no longer needed goes last.
finish() {
  code=$1
  shift
  rm -f -- "$site/.maintenance"
  in_wordpress cache flush
  rm -rf -- "$home"
  for word; do
    case $word in /*) rm -rf -- "$word/.wpkeep-restore-$name" ;; esac
  done
  exit "$code"
}

import_from() {
  in_wordpress db import - <"$home/$1"
}

# A later restore removes what a cut off upload left behind. This says that the
# folder may now hold the only copy of something, so that it stays.
: >"$home/begun" || exit 20
for word; do
  case $word in /*) : >"$word/.wpkeep-restore-$name/begun" || exit 20 ;; esac
done

# WordPress ignores a file that is older than ten minutes, but an update that
# broke off leaves it there. Ours lasts for as long as this may run.
find "$site/.maintenance" -mmin +10 -exec rm -f -- {} + 2>/dev/null
(
  set -C
  echo "<?php \$upgrading = $(($(date +%s) + 21600));" >"$site/.maintenance"
) || exit 21

in_wordpress db export "$home/old.sql" --single-transaction --quick --hex-blob &&
  tail -n 5 "$home/old.sql" | grep -q '^-- Dump completed' || finish 22 "$@"
if ! import_from new.sql; then
  import_from old.sql || exit 30
  finish 23 "$@"
fi
if ! put_files "$@"; then
  undo_files "$@" && import_from old.sql || exit 31
  finish 24 "$@"
fi
finish 0 "$@"

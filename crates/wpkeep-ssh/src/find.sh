# Finds WP-CLI and, if the first argument is "sites", WordPress. It only
# looks: it changes nothing and starts neither WordPress nor WP-CLI.
#
# It prints one line for each thing it finds. Login files can print as well, so
# every line has a name of its own:
#   wpkeep-wp:/usr/local/bin/wp
#   wpkeep-site:own:7.0:/home/bakery/public_html
#   wpkeep-cut            (the search took too long and isn't complete)
#
# Any POSIX shell can run this, because small servers often have no bash.

is_root=
[ "$(id -u)" != 0 ] || is_root=1
home=$(cd -P -- "${HOME:-/}" 2>/dev/null && pwd -P)
# Without a home folder of its own, an account starts in /.
[ "$home" != / ] || home=

# Stops a command that hangs, where the server can do that.
at_most() {
    if command -v timeout >/dev/null 2>&1; then timeout "$@"; else shift; "$@"; fi
}

is_program() {
    case $1 in
    # WP-CLI runs as the owner of the site, who can't open root's own files.
    /root/*) [ -z "$is_root" ] || return 1 ;;
    /*) ;;
    *) return 1 ;;
    esac
    [ -f "$1" ] && [ -x "$1" ]
}

find_wp() {
    # The same as `which wp`, which not every server has.
    wp=$(command -v wp 2>/dev/null)
    if is_program "$wp"; then return; fi
    for wp in /usr/local/bin/wp /usr/bin/wp /opt/bitnami/wp-cli/bin/wp \
        ${home:+"$home/bin/wp" "$home/.local/bin/wp" "$home/wp-cli.phar" \
            "$home/.composer/vendor/bin/wp" "$home/.config/composer/vendor/bin/wp"}; do
        if is_program "$wp"; then return; fi
    done
    # A command over SSH doesn't read the files that set up a normal login, and
    # those can name more folders with programs.
    case ${SHELL##*/} in
    sh | bash | dash | ksh | zsh)
        wp=$(at_most 5 "$SHELL" -lc 'command -v wp' 2>/dev/null | tail -n 1)
        if is_program "$wp"; then return; fi
        ;;
    esac
    wp=
}

# Prints the wp-load.php of every WordPress below a folder. Hidden folders and
# large ones that never hold a site of their own are left out. All searches
# together get a few seconds, because WPKeep waits for them while it connects.
search() {
    [ -d "$1" ] || return 0
    left=$((stop_at - $(date +%s)))
    if [ "$left" -le 0 ]; then
        echo wpkeep-cut
        return
    fi
    at_most "$left" find "$1" -maxdepth "$2" \
        -type d \( -name '.?*' -o -name wp-admin -o -name wp-content -o -name wp-includes \
        -o -name node_modules -o -name vendor -o -name logs -o -name mail -o -name tmp \) -prune \
        -o -type f -name wp-load.php -print 2>/dev/null
    # What `timeout` answers when it had to stop something. The second one
    # comes from BusyBox.
    case $? in 124 | 143) echo wpkeep-cut ;; esac
}

search_everywhere() {
    if [ -n "$home" ]; then
        search "$home" 6
        # Some hosts keep the sites elsewhere and put a link in the home folder.
        for link in "$home"/*; do
            if [ ! -L "$link" ] || [ ! -d "$link" ]; then continue; fi
            folder=$(cd -P -- "$link" 2>/dev/null && pwd -P) || continue
            case $folder in
            / | "$home" | "$home"/*) ;;
            *) search "$folder" 5 ;;
            esac
        done
    fi
    for folder in ${is_root:+/home} /var/www /srv /www/wwwroot /usr/share/nginx /opt/bitnami; do
        search "$folder" 6
    done
}

show_site() {
    folder=${1%/wp-load.php}
    version=$folder/wp-includes/version.php
    [ -f "$1" ] && [ -f "$version" ] || return 0
    # A copy without settings is no site. WordPress also looks one folder up.
    [ -f "$folder/wp-config.php" ] || [ -f "${folder%/*}/wp-config.php" ] || return 0
    # Only the account's own sites may be used without asking, because WP-CLI
    # runs the code of the site.
    whose=other
    if [ -n "$is_root" ] || [ -O "$1" ]; then whose=own; fi
    case $folder in "${home:-/nowhere}" | "${home:-/nowhere}"/*) whose=own ;; esac
    number=$(sed -n "s/^\$wp_version *= *'\([0-9A-Za-z.-]*\)'.*/\1/p" "$version" 2>/dev/null | head -n 1)
    printf 'wpkeep-site:%s:%s:%s\n' "$whose" "$number" "$folder"
}

find_wp
[ -z "$wp" ] || printf 'wpkeep-wp:%s\n' "$wp"

if [ "$1" = sites ]; then
    stop_at=$(($(date +%s) + 12))
    search_everywhere | while IFS= read -r file; do
        if [ "$file" = wpkeep-cut ]; then echo "$file"; else show_site "$file"; fi
    done
fi
exit 0

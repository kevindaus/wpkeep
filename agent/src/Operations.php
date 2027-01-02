<?php

namespace WPKeep\Agent;

/** Everything this agent can do. A request picks one by name and can't add any. */
final class Operations
{
    /** Until the user confirms the site, the agent does nothing else. */
    const BEFORE_PAIRING = ['pair.begin', 'pair.confirm', 'agent.revoke'];
    /** These need no permission. The rest is in the agent's settings. */
    const ALWAYS = ['system.status', 'system.identify', 'pair.confirm', 'pair.rebind', 'agent.revoke', 'key.replace',
        'update.begin', 'update.files', 'update.switch', 'update.undo', 'update.finish'];
    /** What each one takes, all of it text except "files". The rest takes nothing. */
    const INPUT = [
        'key.replace' => ['newKey', 'proof'],
        'update.begin' => ['list', 'signature'],
        'update.files' => ['files'],
    ];
    /** Allowed where the site isn't the one that the user confirmed. */
    const ON_ANOTHER_SITE = ['system.identify', 'pair.begin', 'pair.rebind'];
    /** The longest overdue. WPKeep refuses a longer list. */
    const MOST_NAMED_TASKS = 50;

    public static function isAllowed(string $operation, Settings $settings, Pairing $pairing): bool
    {
        if (!$pairing->isComplete()) {
            return in_array($operation, self::BEFORE_PAIRING, true);
        }
        return in_array($operation, self::ALWAYS, true)
            || !in_array($operation, self::BEFORE_PAIRING, true) && in_array($operation, $settings->grants, true);
    }

    /**
     * How WordPress has to start for an operation, or '' if it needn't. Null
     * if there is no such operation.
     */
    public static function needs(string $operation, int $version): ?string
    {
        switch ($operation . ' ' . $version) {
            case 'system.status 1':
            case 'pair.confirm 1':
            case 'agent.revoke 1':
            case 'key.replace 1':
            case 'update.begin 1':
            case 'update.files 1':
            case 'update.switch 1':
            case 'update.undo 1':
            case 'update.finish 1':
                return '';
            case 'pair.begin 1':
            case 'pair.rebind 1':
            case 'system.identify 1':
            case 'system.info 1':
            case 'plugins.list 1':
            case 'themes.list 1':
            case 'site.health 1':
            case 'cron.status 1':
                return WordPress::QUIET;
            case 'site.check 1':
                return WordPress::FULL;
            default:
                return null;
        }
    }

    public static function takes(string $operation, array $input): bool
    {
        $names = self::INPUT[$operation] ?? [];
        foreach ($names as $name) {
            $value = $input[$name] ?? null;
            if ($name === 'files' ? !is_array($value) : !is_string($value)) {
                return false;
            }
        }
        return count($input) === count($names);
    }

    /** @throws Refused if the agent can't save what it has to, or an update isn't right. */
    public static function run(string $operation, array $input, Settings $settings, Pairing $pairing, Update $update): array
    {
        switch ($operation) {
            case 'system.status':
                return [
                    'agent_version' => WPKEEP_AGENT_VERSION,
                    'php_version' => PHP_VERSION,
                    'operations' => array_values(array_filter($settings->grants, static function ($name) {
                        return self::needs($name, 1) !== null;
                    })),
                ];
            case 'system.identify':
                return self::identify();
            case 'pair.begin':
            case 'pair.rebind':
                $site = self::identify();
                $pairing->setSite($site);
                return $site + self::introduce();
            case 'pair.confirm':
                return ['paired' => $pairing->complete()];
            case 'key.replace':
                return ['offered' => self::offerKey($input, $settings, $pairing)];
            case 'update.begin':
                return $update->begin($input['list'], $input['signature']);
            case 'update.files':
                return $update->save($input['files']);
            case 'update.switch':
                return $update->switch();
            case 'update.undo':
                return $update->undo();
            case 'update.finish':
                return $update->finish();
            case 'system.info':
                return self::info();
            case 'plugins.list':
                return ['plugins' => self::plugins()];
            case 'themes.list':
                return ['themes' => self::themes()];
            case 'site.health':
                return self::health();
            case 'cron.status':
                return self::tasks();
            case 'site.check':
                // It got this far.
                return ['problem' => null];
            default:
                throw new \LogicException();
        }
    }

    /** WPKeep has to prove that it holds the new key. */
    private static function offerKey(array $input, Settings $settings, Pairing $pairing): bool
    {
        $key = Signing::decode($input['newKey']);
        $text = Signing::keyText($settings->agent, $input['newKey']);
        if (trim($key, "\0") === '' || !Signing::verify(Signing::decode($input['proof']), $text, $key)) {
            return false;
        }
        $pairing->offerKey($key);
        return true;
    }

    /** The values are the same as over SSH, or WPKeep would see two sites. */
    public static function identify(): array
    {
        $database = null;
        if (defined('DB_HOST') && defined('DB_NAME') && isset($GLOBALS['table_prefix'])) {
            $database = hash('sha256', implode("\0", [DB_HOST, DB_NAME, $GLOBALS['table_prefix']]));
        }
        return ['home_url' => (string) get_option('home'), 'database_hash' => $database];
    }

    /** What helps the user to recognise the site. */
    private static function introduce(): array
    {
        return [
            'name' => (string) get_option('blogname'),
            'wordpress_version' => (string) $GLOBALS['wp_version'],
            'php_version' => PHP_VERSION,
            'agent_version' => WPKEEP_AGENT_VERSION,
        ];
    }

    private static function info(): array
    {
        $installed = (string) $GLOBALS['wp_version'];
        $update = null;
        // WordPress's own note. Asking for updates would change the site.
        $note = get_site_transient('update_core');
        // A note from before the last update of WordPress is out of date.
        if (is_object($note) && ($note->version_checked ?? null) === $installed && is_array($note->updates ?? null)) {
            foreach ($note->updates as $offer) {
                $newer = $offer->current ?? null;
                if (($offer->response ?? null) === 'upgrade' && is_string($newer) && $newer !== $installed) {
                    $update = $newer;
                    break;
                }
            }
        }
        return [
            'wordpress_version' => $installed,
            'wordpress_update' => $update,
            'php_version' => PHP_VERSION,
            'php_source' => 'website',
            'multisite' => is_multisite(),
        ];
    }

    private static function plugins(): array
    {
        require_once ABSPATH . 'wp-admin/includes/plugin.php';
        $list = [];
        foreach (get_plugins() as $file => $about) {
            $list[] = [
                'file' => (string) $file,
                'name' => (string) $about['Name'],
                'version' => (string) $about['Version'],
                'active' => is_plugin_active($file),
                'update' => self::update('update_plugins', (string) $file),
            ];
        }
        return $list;
    }

    private static function themes(): array
    {
        $active = get_option('stylesheet');
        $parent = get_option('template');
        $list = [];
        // Null means broken themes as well.
        foreach (wp_get_themes(['errors' => null]) as $theme) {
            $folder = $theme->get_stylesheet();
            $list[] = [
                'folder' => (string) $folder,
                'name' => (string) $theme->get('Name'),
                'version' => (string) $theme->get('Version'),
                'state' => $folder === $active ? 'active' : ($folder === $parent ? 'parent' : 'inactive'),
                'update' => self::update('update_themes', (string) $folder),
            ];
        }
        return $list;
    }

    /** Settings, and no opinion about them. WPKeep has the rules. */
    private static function health(): array
    {
        $registration = ['state' => 'closed'];
        if (get_option('users_can_register')) {
            $role = self::text('default_role');
            $registration = $role === null ? null : ['state' => 'open', 'role' => $role];
        }
        $public = get_option('blog_public', null);
        return [
            'errors_shown' => self::showsErrors(),
            'error_log' => self::errorLog(),
            'registration' => $registration,
            'home' => self::text('home'),
            'address' => self::text('siteurl'),
            'hidden_from_search' => $public === null ? null : !$public,
        ];
    }

    private static function text(string $option): ?string
    {
        $text = get_option($option);
        return is_string($text) && $text !== '' ? $text : null;
    }

    /** As in wp_debug_mode(). The agent has changed PHP's own setting. */
    private static function showsErrors(): ?bool
    {
        if (!WP_DEBUG) {
            return false;
        }
        return WP_DEBUG_DISPLAY === null ? null : (bool) WP_DEBUG_DISPLAY;
    }

    /** Never the path itself, because it says much about a server. */
    private static function errorLog(): string
    {
        if (!WP_DEBUG || !WP_DEBUG_LOG) {
            return 'off';
        }
        if (in_array(strtolower((string) WP_DEBUG_LOG), ['true', '1'], true)) {
            return WP_CONTENT_DIR === ABSPATH . 'wp-content' ? 'usual' : 'elsewhere';
        }
        return is_string(WP_DEBUG_LOG) ? 'elsewhere' : 'off';
    }

    /** WordPress's own list. Looking at it runs nothing. */
    private static function tasks(): array
    {
        $now = time();
        $list = get_option('cron');
        $list = is_array($list) ? $list : [];
        ksort($list);
        $scheduled = $overdue = 0;
        $named = [];
        $next = null;
        foreach ($list as $due => $hooks) {
            // One entry is the version of the list. The last second that a
            // date can show is in the year 9999.
            if (!is_int($due) || $due < 0 || $due > 253402300799 || !is_array($hooks)) {
                continue;
            }
            $date = gmdate('Y-m-d\TH:i:s\Z', $due);
            foreach ($hooks as $hook => $events) {
                $events = is_array($events) ? count($events) : 0;
                $scheduled += $events;
                // A task that is due this minute is about to run.
                if ($now - $due <= 60) {
                    $next = $next ?? ($events > 0 ? $date : null);
                    continue;
                }
                $overdue += $events;
                for ($i = 0; $i < $events && count($named) < self::MOST_NAMED_TASKS; $i++) {
                    $named[] = ['hook' => (string) $hook, 'due_at' => $date];
                }
            }
        }
        return [
            'disabled' => defined('DISABLE_WP_CRON') && DISABLE_WP_CRON,
            'address' => self::text('siteurl'),
            'scheduled' => $scheduled,
            'overdue' => $overdue,
            'overdue_tasks' => $named,
            'next_at' => $next,
        ];
    }

    /** The newer version, if this site can install it. From WordPress's own note. */
    private static function update(string $note, string $item): ?string
    {
        $known = get_site_transient($note);
        $offer = is_object($known) ? (array) ($known->response[$item] ?? []) : [];
        $version = $offer['new_version'] ?? null;
        if (!is_string($version) || $version === '') {
            return null;
        }
        foreach (['requires_php' => PHP_VERSION, 'requires' => $GLOBALS['wp_version']] as $what => $has) {
            $needed = $offer[$what] ?? null;
            if (is_string($needed) && $needed !== '' && version_compare($has, $needed, '<')) {
                return null;
            }
        }
        return $version;
    }
}

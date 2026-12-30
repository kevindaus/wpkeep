<?php

namespace WPKeep\Agent;

/** Everything this agent can do. A request picks one by name and can't add any. */
final class Operations
{
    /**
     * How WordPress has to start for an operation, or '' if it needn't. Null
     * if there is no such operation.
     */
    public static function needs(string $operation, int $version): ?string
    {
        switch ($operation . ' ' . $version) {
            case 'system.status 1':
                return '';
            case 'system.identify 1':
            case 'system.info 1':
            case 'plugins.list 1':
            case 'themes.list 1':
                return WordPress::QUIET;
            case 'site.check 1':
                return WordPress::FULL;
            default:
                return null;
        }
    }

    /** @param string[] $grants */
    public static function run(string $operation, array $grants): array
    {
        switch ($operation) {
            case 'system.status':
                return [
                    'agent_version' => WPKEEP_AGENT_VERSION,
                    'php_version' => PHP_VERSION,
                    'operations' => array_values(array_filter($grants, static function ($name) {
                        return self::needs($name, 1) !== null;
                    })),
                ];
            case 'system.identify':
                return self::identify();
            case 'system.info':
                return self::info();
            case 'plugins.list':
                return ['plugins' => self::plugins()];
            case 'themes.list':
                return ['themes' => self::themes()];
            case 'site.check':
                // It got this far.
                return ['problem' => null];
            default:
                throw new \LogicException();
        }
    }

    /** The values are the same as over SSH, or WPKeep would see two sites. */
    private static function identify(): array
    {
        $database = null;
        if (defined('DB_HOST') && defined('DB_NAME') && isset($GLOBALS['table_prefix'])) {
            $database = hash('sha256', implode("\0", [DB_HOST, DB_NAME, $GLOBALS['table_prefix']]));
        }
        return ['home_url' => (string) get_option('home'), 'database_hash' => $database];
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

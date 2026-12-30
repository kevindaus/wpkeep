<?php

namespace WPKeep\Agent;

/** Prepares the start of WordPress, and explains why it failed. */
final class WordPress
{
    /** Without plugins and the theme, so that a broken one can't stop a read. */
    const QUIET = 'quiet';
    /** With everything that is switched on, as for a visitor. */
    const FULL = 'full';

    /** @var bool While WordPress starts, some of its settings are different. */
    private static $starting = false;

    /** Null if WordPress can be started now, and otherwise why not. */
    public static function prepare(string $mode): ?array
    {
        if (!is_file(WPKEEP_SITE . '/wp-load.php')) {
            return self::reason('no_wordpress');
        }
        // WordPress also looks one folder higher.
        $above = dirname(WPKEEP_SITE);
        if (!is_file(WPKEEP_SITE . '/wp-config.php')
            && (!@is_file($above . '/wp-config.php') || @is_file($above . '/wp-settings.php'))) {
            return self::reason('no_config');
        }

        self::pretendHomePage();
        self::$starting = true;
        // A page cache would answer with a page and stop.
        self::change('enable_loading_advanced_cache_dropin', false);
        self::change('enable_maintenance_mode', false);
        // The agent reports crashes itself.
        self::change('wp_fatal_error_handler_enabled', false);
        if ($mode === self::QUIET) {
            self::change('pre_option_active_plugins', []);
            self::change('pre_site_option_active_sitewide_plugins', []);
            // No theme has this name, so none is loaded.
            self::change('pre_option_template', 'wpkeep-no-theme');
            self::change('pre_option_stylesheet', 'wpkeep-no-theme');
        }
        // A read shouldn't start the site's scheduled work.
        $GLOBALS['wp_filter']['muplugins_loaded'][10]['wpkeep'] = [
            'function' => static function () {
                remove_action('init', 'wp_cron');
            },
            'accepted_args' => 0,
        ];
        return null;
    }

    /** @param mixed $value */
    private static function change(string $name, $value): void
    {
        // WordPress takes over what is in this list before it starts.
        $GLOBALS['wp_filter'][$name][10]['wpkeep'] = [
            'function' => static function ($usual = false) use ($value) {
                return self::$starting ? $value : $usual;
            },
            'accepted_args' => 1,
        ];
    }

    public static function started(): void
    {
        self::$starting = false;
    }

    /** Plugins look at the request, and must not see this one. */
    private static function pretendHomePage(): void
    {
        $folder = rtrim(dirname(dirname((string) ($_SERVER['SCRIPT_NAME'] ?? '/'))), '/\\') . '/';
        $_SERVER['REQUEST_URI'] = $folder;
        $_SERVER['REQUEST_METHOD'] = 'GET';
        $_SERVER['QUERY_STRING'] = '';
        $_SERVER['SCRIPT_NAME'] = $_SERVER['PHP_SELF'] = $folder . 'index.php';
        $_SERVER['SCRIPT_FILENAME'] = WPKEEP_SITE . '/index.php';
        foreach (['PROTOCOL', 'AGENT', 'TIMESTAMP', 'NONCE', 'SIGNATURE', 'VERSION'] as $name) {
            unset($_SERVER['HTTP_X_WPKEEP_' . $name]);
        }
        unset($_SERVER['CONTENT_TYPE'], $_SERVER['CONTENT_LENGTH'], $_SERVER['HTTP_CONTENT_TYPE']);
        $_GET = $_POST = $_REQUEST = $_COOKIE = $_FILES = [];
    }

    /** Whether a plugin sent the visitor elsewhere, which only a working site can do. */
    public static function redirected(): bool
    {
        foreach (headers_list() as $header) {
            if (stripos($header, 'Location:') === 0) {
                return self::fatalError() === null && self::isInstalled();
            }
        }
        return false;
    }

    /**
     * Why WordPress ended early. The text of an error can hold passwords, so
     * only the name of a function and of a file is taken from it.
     */
    public static function whyItStopped(): array
    {
        $error = self::fatalError();
        if ($error !== null) {
            return self::explain($error['type'], $error['message'], $error['file'], $error['line']);
        }
        $needed = $GLOBALS['required_php_version'] ?? null;
        if (is_string($needed) && version_compare(PHP_VERSION, $needed, '<')) {
            return self::reason('php_too_old');
        }
        if (!extension_loaded('mysqli')) {
            return self::reason('no_mysql');
        }
        $database = $GLOBALS['wpdb'] ?? null;
        if (is_object($database) && empty($database->ready)) {
            return self::reason('database');
        }
        return self::reason(self::isInstalled() ? 'stopped' : 'no_tables');
    }

    public static function explain(int $type, string $message, string $file, int $line): array
    {
        $found = [];
        if (strpos($message, 'Allowed memory size') !== false || strpos($message, 'Out of memory') !== false) {
            $reason = self::reason('memory');
        } elseif (strpos($message, 'Maximum execution time') !== false) {
            $reason = self::reason('time');
        } elseif ($type === E_PARSE) {
            $reason = self::reason('syntax');
        } elseif (strpos($message, 'Failed opening required') !== false) {
            $reason = self::reason('missing_file');
        } elseif (preg_match('/Call to undefined function ([A-Za-z0-9_\\\\]{1,200})\(\)/', $message, $found)) {
            $reason = self::reason('missing_function') + ['function' => $found[1]];
        } else {
            $reason = self::reason('error');
        }
        $file = strtr($file, '\\', '/');
        if (preg_match('#/((?:wp-content|wp-includes|wp-admin)/[A-Za-z0-9_./-]{1,200}\.php|wp-config\.php)$#D', $file, $found)) {
            $reason += ['file' => $found[1], 'line' => $line];
        }
        return $reason;
    }

    private static function fatalError(): ?array
    {
        $error = error_get_last();
        $fatal = E_ERROR | E_PARSE | E_CORE_ERROR | E_COMPILE_ERROR | E_USER_ERROR | E_RECOVERABLE_ERROR;
        return $error !== null && ($error['type'] & $fatal) ? $error : null;
    }

    private static function isInstalled(): bool
    {
        // This is asked after WordPress stopped, so it may not be all there.
        return !function_exists('is_blog_installed') || !isset($GLOBALS['wpdb']) || is_blog_installed();
    }

    private static function reason(string $word): array
    {
        return ['reason' => $word];
    }
}

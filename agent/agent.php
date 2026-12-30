<?php
/**
 * The WPKeep Agent. It lets the WPKeep app on its owner's computer read this
 * WordPress site, over signed requests. See
 * https://github.com/kevindaus/wpkeep/tree/main/agent
 *
 * This file only picks the version to run. No update ever changes it, so it
 * can always bring the old version back.
 */

namespace WPKeep\Agent;

// The folder that holds WordPress, which this one was put in.
define('WPKEEP_SITE', dirname(__DIR__));
// How long a new version may be tried, and an old one brought back.
define('WPKEEP_TRIAL_SECONDS', 3600);

ini_set('display_errors', '0');
// Nothing that plugins or PHP print may reach the answer.
ob_start(static function () {
    return '';
});

/** After this time, only the current version can be reached. */
function isRecent(string $version): bool
{
    return is_dir(__DIR__ . '/' . $version)
        && abs(time() - (int) filemtime(__DIR__ . '/' . $version)) < WPKEEP_TRIAL_SECONDS;
}

// Each version checks the request itself. The header is only a choice between
// versions that were signed by the maker of WPKeep.
$wpkeepVersion = (string) ($_SERVER['HTTP_X_WPKEEP_VERSION'] ?? '');
if ($wpkeepVersion === 'incoming' && isRecent('incoming')) {
    require __DIR__ . '/incoming/start.php';
} elseif ($wpkeepVersion === 'previous' && isRecent('previous')) {
    require __DIR__ . '/previous/start.php';
} elseif (is_file(__DIR__ . '/src/start.php')) {
    require __DIR__ . '/src/start.php';
} else {
    // The server stopped in the middle of an update.
    require __DIR__ . '/previous/start.php';
}

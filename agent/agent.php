<?php
/**
 * The WPKeep Agent. It lets the WPKeep app on its owner's computer read this
 * WordPress site, over signed requests. See
 * https://github.com/kevindaus/wpkeep/tree/main/agent
 */

namespace WPKeep\Agent;

define('WPKEEP_AGENT_VERSION', '0.1.0');
// The folder that holds WordPress, which this one was put in.
define('WPKEEP_SITE', dirname(__DIR__));

ini_set('display_errors', '0');
// Nothing that plugins or PHP print may reach the answer.
ob_start(static function () {
    return '';
});

require __DIR__ . '/src/Refused.php';
require __DIR__ . '/src/PrivateFile.php';
require __DIR__ . '/src/Settings.php';
require __DIR__ . '/src/State.php';
require __DIR__ . '/src/Pairing.php';
require __DIR__ . '/src/Removal.php';
require __DIR__ . '/src/Signing.php';
require __DIR__ . '/src/Request.php';
require __DIR__ . '/src/WordPress.php';
require __DIR__ . '/src/Operations.php';
require __DIR__ . '/src/Agent.php';

$wpkeepAgent = new Agent(__DIR__);
// Ends here unless the request is genuine and needs WordPress.
$wpkeepAgent->receive();
// Here and not in a function, because plugins expect their variables to be
// global.
require WPKEEP_SITE . '/wp-load.php';
$wpkeepAgent->finish();

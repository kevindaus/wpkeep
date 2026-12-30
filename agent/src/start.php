<?php

namespace WPKeep\Agent;

if (!defined('WPKEEP_SITE')) {
    // Someone opened this file itself.
    http_response_code(404);
    exit;
}

define('WPKEEP_AGENT_VERSION', '0.1.0');

require __DIR__ . '/Refused.php';
require __DIR__ . '/PrivateFile.php';
require __DIR__ . '/Settings.php';
require __DIR__ . '/State.php';
require __DIR__ . '/Pairing.php';
require __DIR__ . '/ReleaseKeys.php';
require __DIR__ . '/Release.php';
require __DIR__ . '/Update.php';
require __DIR__ . '/Removal.php';
require __DIR__ . '/Signing.php';
require __DIR__ . '/Request.php';
require __DIR__ . '/WordPress.php';
require __DIR__ . '/Operations.php';
require __DIR__ . '/Agent.php';

$wpkeepAgent = new Agent(dirname(__DIR__));
// Ends here unless the request is genuine and needs WordPress.
$wpkeepAgent->receive();
// Here and not in a function, because plugins expect their variables to be
// global.
require WPKEEP_SITE . '/wp-load.php';
$wpkeepAgent->finish();

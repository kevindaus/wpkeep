<?php
/** What WordPress would note after it asked for updates. */

$offer = fn(string $name, array $more = []) => (object) ($more + ['slug' => $name, 'new_version' => '9.9', 'package' => 'https://example.com/a.zip']);
set_site_transient('update_plugins', (object) [
    'last_checked' => time(),
    'response' => [
        'noisy.php' => $offer('noisy'),
        // Needs a PHP that no server has yet.
        'plain/plain.php' => $offer('plain', ['requires_php' => '99.0']),
    ],
    'no_update' => ['hello.php' => $offer('hello')],
    'translations' => [],
]);
set_site_transient('update_themes', (object) [
    'last_checked' => time(),
    'response' => ['child' => (array) $offer('child'), 'damaged' => (array) $offer('damaged', ['requires' => '99.0'])],
    'translations' => [],
]);
set_site_transient('update_core', (object) [
    'updates' => [
        (object) ['response' => 'upgrade', 'current' => '9.9'],
        (object) ['response' => 'autoupdate', 'current' => '9.8'],
    ],
    'last_checked' => time(),
    'version_checked' => $GLOBALS['wp_version'],
    'translations' => [],
]);

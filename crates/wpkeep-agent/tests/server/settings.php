<?php
/** Writes two paired agents for a test site. The keys are public. */

require '/agent/src/PrivateFile.php';

[, $folder, $home, $prefix] = $argv;
$all = json_decode(file_get_contents('/agent/tests/vectors.json'), true);
foreach (['agent', 'reader'] as $agent) {
    save("$folder/$agent/config.php", [
        'agent' => $all['agent'],
        'appKey' => $all['appPublicKey'],
        'grants' => $agent === 'agent' ? ['made.up'] : ['system.info', 'plugins.list', 'themes.list', 'site.check',
            'site.health', 'cron.status'],
        'made' => 0,
    ]);
    save("$folder/$agent/state/keys.php", [
        'secretKey' => $all['agentSecretKey'],
        'site' => ['home_url' => $home, 'database_hash' => hash('sha256', "db\0wp\0$prefix")],
        'paired' => true,
    ]);
}

function save(string $file, array $data): void
{
    file_put_contents($file, WPKeep\Agent\PrivateFile::GUARD . json_encode($data));
    // The tests change them from outside the container, as another user.
    chmod($file, 0666);
}

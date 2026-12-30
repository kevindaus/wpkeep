<?php
/** Writes the settings of each test site. The keys are public. */

require '/agent/src/PrivateFile.php';

$all = json_decode(file_get_contents('/agent/tests/vectors.json'), true);
foreach (array_slice($argv, 1) as $folder) {
    save("$folder/config.php", [
        'agent' => $all['agent'],
        'appKey' => $all['appPublicKey'],
        'grants' => basename($folder) === 'agent'
            ? ['system.status', 'made.up']
            : ['system.status', 'system.identify', 'system.info', 'plugins.list', 'themes.list', 'site.check'],
    ]);
    save("$folder/state/keys.php", ['secretKey' => $all['agentSecretKey']]);
}

function save(string $file, array $data): void
{
    file_put_contents($file, WPKeep\Agent\PrivateFile::GUARD . json_encode($data));
    // The tests change them from outside the container, as another user.
    chmod($file, 0666);
}

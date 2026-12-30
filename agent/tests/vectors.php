<?php
/** Checks that PHP makes and accepts the same signatures as WPKeep. */

namespace WPKeep\Agent;

define('WPKEEP_SITE', getenv('SITE') ?: '/nowhere');
require __DIR__ . '/../src/Refused.php';
require __DIR__ . '/../src/Signing.php';

function same(string $expected, string $found, string $what): void
{
    if ($expected !== $found) {
        fwrite(STDERR, "$what differs\n");
        exit(1);
    }
}

$all = json_decode(file_get_contents(__DIR__ . '/vectors.json'), true);
foreach ($all['requests'] as $one) {
    $text = Signing::requestText(
        'POST',
        $one['path'],
        $all['agent'],
        (string) $one['timestamp'],
        $one['nonce'],
        $one['body']
    );
    check($one, $text, $all['appPublicKey'], $all['appSeed']);
}
foreach ($all['answers'] as $one) {
    $text = Signing::answerText($all['agent'], $one['nonce'], $one['body']);
    check($one, $text, $all['agentPublicKey'], $all['agentSeed']);
}

function check(array $one, string $text, string $publicKey, string $seed): void
{
    same($one['text'], $text, $one['name'] . ': text');
    $signature = Signing::decode($one['signature']);
    $publicKey = Signing::decode($publicKey);
    $secretKey = Signing::decode($seed) . $publicKey;
    same($one['signature'], Signing::encode(Signing::sign($text, $secretKey)), $one['name'] . ': signature');
    same('1', (string) Signing::verify($signature, $text, $publicKey), $one['name'] . ': check');
    same('', (string) Signing::verify($signature, $text . ' ', $publicKey), $one['name'] . ': changed text');
    same('', (string) Signing::verify('', $text, $publicKey), $one['name'] . ': no signature');
    same('', (string) Signing::verify(str_repeat("\0", 64), $text, $publicKey), $one['name'] . ': zeros');
    $signature[10] = chr(ord($signature[10]) ^ 1);
    same('', (string) Signing::verify($signature, $text, $publicKey), $one['name'] . ': changed signature');
}

// One value has one spelling.
same('', Signing::decode('AB'), 'loose base64');
same("\0", Signing::decode('AA'), 'strict base64');
echo PHP_VERSION, extension_loaded('sodium') ? " with sodium\n" : " with WordPress's copy of sodium\n";

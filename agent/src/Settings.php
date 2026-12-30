<?php

namespace WPKeep\Agent;

/** What WPKeep wrote for this one site. Without all of it, every request is refused. */
final class Settings
{
    /** An agent that nobody pairs switches itself off after a day. */
    const PAIRING_SECONDS = 86400;

    /** @var string */
    public $agent;
    /** @var string[] The keys that WPKeep's signatures are checked with. The second is a new one that isn't in use yet. */
    public $appKeys;
    /** @var string[] The operations this agent may run. */
    public $grants;

    public static function read(string $folder, Pairing $pairing): self
    {
        if ($pairing->isRevoked()) {
            throw new Refused('revoked');
        }
        $config = PrivateFile::readJson($folder . '/config.php');
        $settings = new self();
        $settings->agent = self::text($config, 'agent', '/^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/D');
        $settings->appKeys = $pairing->appKeys(self::key($config, 'appKey', Signing::PUBLIC_KEY_BYTES));
        $grants = $config['grants'] ?? null;
        if (!is_array($grants) || $grants !== array_filter($grants, 'is_string')) {
            throw new Refused('settings');
        }
        $settings->grants = $grants;
        $made = $config['made'] ?? null;
        if (!$pairing->isComplete() && (!is_int($made) || time() > $made + self::PAIRING_SECONDS)) {
            throw new Refused('not paired in time');
        }
        return $settings;
    }

    public static function text(?array $from, string $name, string $pattern): string
    {
        $value = $from[$name] ?? null;
        if (!is_string($value) || !preg_match($pattern, $value)) {
            throw new Refused('settings');
        }
        return $value;
    }

    public static function key(?array $from, string $name, int $bytes): string
    {
        $key = Signing::decode(self::text($from, $name, '/^[A-Za-z0-9_-]+$/D'));
        // A key of zeros is what a mistake leaves behind, and it must never work.
        if (strlen($key) !== $bytes || trim($key, "\0") === '') {
            throw new Refused('settings');
        }
        return $key;
    }
}

<?php

namespace WPKeep\Agent;

/** What WPKeep wrote for this one site. Without all of it, every request is refused. */
final class Settings
{
    /** @var string */
    public $agent;
    /** @var string The key that WPKeep's signatures are checked with. */
    public $appKey;
    /** @var string The key this agent signs its answers with. */
    public $ownSecretKey;
    /** @var string[] The operations this agent may run. */
    public $grants;

    public static function read(string $folder): self
    {
        $config = PrivateFile::readJson($folder . '/config.php');
        $keys = PrivateFile::readJson($folder . '/state/keys.php');
        $settings = new self();
        $settings->agent = self::text($config, 'agent', '/^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/D');
        $settings->appKey = self::key($config, 'appKey', Signing::PUBLIC_KEY_BYTES);
        $settings->ownSecretKey = self::key($keys, 'secretKey', Signing::SECRET_KEY_BYTES);
        $grants = $config['grants'] ?? null;
        if (!is_array($grants) || $grants !== array_filter($grants, 'is_string')) {
            throw new Refused('settings');
        }
        $settings->grants = $grants;
        return $settings;
    }

    private static function text(?array $from, string $name, string $pattern): string
    {
        $value = $from[$name] ?? null;
        if (!is_string($value) || !preg_match($pattern, $value)) {
            throw new Refused('settings');
        }
        return $value;
    }

    private static function key(?array $from, string $name, int $bytes): string
    {
        $key = Signing::decode(self::text($from, $name, '/^[A-Za-z0-9_-]+$/D'));
        // A key of zeros is what a mistake leaves behind, and it must never work.
        if (strlen($key) !== $bytes || trim($key, "\0") === '') {
            throw new Refused('settings');
        }
        return $key;
    }
}

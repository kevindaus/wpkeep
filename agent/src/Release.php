<?php

namespace WPKeep\Agent;

/** A list of the files of one version, signed by the maker of WPKeep. */
final class Release
{
    const MOST_BYTES = 20000;
    /** What every Ed25519 key in ssh-keygen's format starts with. */
    const KEY_START = "\0\0\0\x0bssh-ed25519\0\0\0\x20";

    /** @var string */
    public $version;
    /** @var string[] The SHA-256 hash of each file in "src", by its name there. */
    public $files = [];

    /**
     * @param string $list JSON, exactly as it was signed.
     * @throws Refused with a reason that WPKeep knows.
     */
    public static function check(string $folder, string $list, string $signature): self
    {
        if (strlen($list) > self::MOST_BYTES || !self::isSigned($list, Signing::decode($signature))) {
            throw new Refused('signature');
        }
        $about = json_decode($list, true, 8);
        if (!is_array($about) || ($about['product'] ?? null) !== 'wpkeep-agent') {
            throw new Refused('signature');
        }
        $release = new self();
        $release->version = self::text($about, 'version', '/^[0-9]{1,5}(\.[0-9]{1,5}){2}$/D');
        if (version_compare($release->version, WPKEEP_AGENT_VERSION, '<=')) {
            throw new Refused('older');
        }
        // Dates in this form sort as text.
        if (gmdate('Y-m-d') > self::text($about, 'expires', '/^[0-9]{4}-[0-9]{2}-[0-9]{2}$/D')) {
            throw new Refused('expired');
        }
        if (version_compare(PHP_VERSION, self::text($about, 'minPhp', '/^[0-9]{1,2}(\.[0-9]{1,2}){1,2}$/D'), '<')) {
            throw new Refused('php');
        }
        $files = is_array($about['files'] ?? null) ? $about['files'] : [];
        foreach ($files as $name => $hash) {
            self::text($files, (string) $name, '/^[0-9a-f]{64}$/D');
            if ($name === 'agent.php') {
                if (!hash_equals($hash, hash('sha256', (string) @file_get_contents($folder . '/agent.php')))) {
                    throw new Refused('entry');
                }
            } elseif (preg_match('~^src/([A-Za-z]{1,40}\.php)$~D', (string) $name, $found)) {
                $release->files[$found[1]] = $hash;
            } else {
                throw new Refused('list');
            }
        }
        if (!isset($files['agent.php'], $release->files['start.php'])) {
            throw new Refused('list');
        }
        return $release;
    }

    private static function text(array $from, string $name, string $pattern): string
    {
        $value = $from[$name] ?? null;
        if (!is_string($value) || !preg_match($pattern, $value)) {
            throw new Refused('list');
        }
        return $value;
    }

    /** The signature is one that "ssh-keygen -Y sign" makes. */
    private static function isSigned(string $list, string $signature): bool
    {
        $text = 'SSHSIG' . self::field('wpkeep-agent-release') . self::field('') . self::field('sha512')
            . self::field(hash('sha512', $list, true));
        foreach (ReleaseKeys::KEYS as $key) {
            $key = (string) base64_decode($key, true);
            $start = strlen(self::KEY_START);
            if (strncmp($key, self::KEY_START, $start) === 0
                && Signing::verify($signature, $text, substr($key, $start))) {
                return true;
            }
        }
        return false;
    }

    private static function field(string $value): string
    {
        return pack('N', strlen($value)) . $value;
    }
}

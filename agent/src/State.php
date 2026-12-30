<?php

namespace WPKeep\Agent;

/** What the agent has to remember between requests. */
final class State
{
    /** Longer than a request can be valid: 120 seconds before and after now. */
    const KEEP_NONCES = 300;
    const REQUESTS_PER_MINUTE = 60;
    const LOG_BYTES = 1000000;

    /** @var string */
    private $folder;

    public function __construct(string $folder)
    {
        $this->folder = $folder . '/state';
    }

    /**
     * Notes that a request was seen. Only the first of several identical ones
     * gets through, also when they arrive at the same moment.
     */
    public function useOnce(int $timestamp, string $nonce): void
    {
        $folder = $this->folder . '/nonces';
        if (!is_dir($folder) && !@mkdir($folder, 0700) && !is_dir($folder)) {
            throw new Refused('state not writable');
        }
        // The time comes first, so that old ones are found by name. The clock
        // of the server's disk may differ from the one of PHP.
        $file = $folder . '/' . $timestamp . '-' . hash('sha256', $nonce);
        $handle = @fopen($file, 'x');
        if ($handle === false) {
            throw new Refused(file_exists($file) ? 'repeated' : 'state not writable');
        }
        fclose($handle);
        $this->forgetOldNonces($folder);
    }

    private function forgetOldNonces(string $folder): void
    {
        $before = time() - self::KEEP_NONCES;
        foreach (scandir($folder) ?: [] as $name) {
            if (preg_match('/^([0-9]{10})-[0-9a-f]{64}$/D', $name, $found) && (int) $found[1] < $before) {
                @unlink($folder . '/' . $name);
            }
        }
    }

    /** False if there were too many requests in this minute. */
    public function withinLimit(): bool
    {
        $handle = @fopen($this->folder . '/rate.php', 'c+');
        if ($handle === false || !flock($handle, LOCK_EX)) {
            throw new Refused('state not writable');
        }
        $minute = intdiv(time(), 60);
        $text = (string) stream_get_contents($handle);
        $seen = json_decode(substr($text, strlen(PrivateFile::GUARD)), true);
        $count = is_array($seen) && ($seen[0] ?? null) === $minute ? (int) ($seen[1] ?? 0) + 1 : 1;
        rewind($handle);
        ftruncate($handle, 0);
        $written = fwrite($handle, PrivateFile::GUARD . json_encode([$minute, $count]));
        fclose($handle);
        if (!$written) {
            throw new Refused('state not writable');
        }
        return $count <= self::REQUESTS_PER_MINUTE;
    }

    /**
     * Adds a line to the log. The words must be the agent's own, or checked
     * already, because anyone can send a request.
     */
    public function log(string $result, string $operation = '', string $run = ''): void
    {
        $file = $this->folder . '/log.php';
        $size = @filesize($file);
        if ($size !== false && $size > self::LOG_BYTES) {
            @rename($file, $this->folder . '/log-old.php');
            clearstatcache();
            $size = false;
        }
        $line = rtrim(gmdate('Y-m-d\TH:i:s\Z') . " $result $operation $run") . "\n";
        @file_put_contents($file, ($size ? '' : PrivateFile::GUARD) . $line, FILE_APPEND | LOCK_EX);
    }
}

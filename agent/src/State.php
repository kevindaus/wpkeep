<?php

namespace WPKeep\Agent;

/** What the agent has to remember between requests. */
final class State
{
    /** Longer than a request can be valid: 120 seconds before and after now. */
    const KEEP_NONCES = 300;
    const REQUESTS_PER_MINUTE = 60;
    const LOG_BYTES = 1000000;

    const FILES = ['keys', 'revoked', 'rate', 'agent-log', 'agent-log-old', 'update'];

    /** @var string */
    private $folder;
    /** @var string[] Where it may be, the best place first. */
    private $places;

    public function __construct(string $folder)
    {
        $this->places = [$folder . '/state'];
        $outside = self::outside($folder);
        if ($outside !== null) {
            $this->places = [$outside, $folder . '/state'];
        }
        $this->folder = $folder . '/state';
        foreach ($this->places as $place) {
            if (@is_dir($place)) {
                $this->folder = $place;
                break;
            }
        }
    }

    /**
     * A folder beside the website's own, which no visitor can reach. Null if
     * the host has no such place.
     */
    private static function outside(string $folder): ?string
    {
        $root = @realpath((string) ($_SERVER['DOCUMENT_ROOT'] ?? ''));
        $inside = @realpath($folder);
        if (!is_string($root) || !is_string($inside) || strpos($inside, $root . '/') !== 0) {
            return null;
        }
        $above = dirname($root);
        $rights = @fileperms($above);
        // Where everyone may write, someone else could put a folder first.
        if ($above === $root || $above === '/' || $rights === false || ($rights & 0002)) {
            return null;
        }
        return $above . '/' . basename($inside) . '-private';
    }

    /** Only a signed request gets this far, so a stranger can't make folders. */
    private function prepare(): void
    {
        if (@is_dir($this->folder)) {
            return;
        }
        foreach ($this->places as $place) {
            if (@mkdir($place, 0700) || @is_dir($place)) {
                $this->folder = $place;
                return;
            }
        }
        throw Refused::cannotSave();
    }

    /** @param string $name One of FILES. */
    public function read(string $name): ?array
    {
        return PrivateFile::readJson($this->file($name));
    }

    public function write(string $name, array $data): void
    {
        PrivateFile::writeJson($this->file($name), $data);
    }

    public function tryWrite(string $name, array $data): bool
    {
        try {
            $this->write($name, $data);
            return true;
        } catch (Refused $error) {
            return false;
        }
    }

    public function delete(string $name): bool
    {
        return Removal::delete($this->file($name));
    }

    /** Answers whether nothing else is left. */
    public function deleteAllBut(?string $kept): bool
    {
        $gone = true;
        foreach (@scandir($this->folder . '/nonces') ?: [] as $name) {
            if (preg_match('/^[0-9]{10}-[0-9a-f]{64}$/D', $name)) {
                $gone = Removal::delete($this->folder . '/nonces/' . $name) && $gone;
            }
        }
        @rmdir($this->folder . '/nonces');
        foreach (self::FILES as $name) {
            $gone = $name === $kept || $this->delete($name) && $gone;
        }
        return $kept !== null ? $gone : @rmdir($this->folder) && $gone;
    }

    private function file(string $name): string
    {
        return $this->folder . '/' . $name . '.php';
    }

    /**
     * Notes that a request was seen. Only the first of several identical ones
     * gets through, also when they arrive at the same moment.
     */
    public function useOnce(int $timestamp, string $nonce): void
    {
        $this->prepare();
        $folder = $this->folder . '/nonces';
        if (!is_dir($folder) && !@mkdir($folder, 0700) && !is_dir($folder)) {
            throw Refused::cannotSave();
        }
        // The time comes first, so that old ones are found by name. The clock
        // of the server's disk may differ from the one of PHP.
        $file = $folder . '/' . $timestamp . '-' . hash('sha256', $nonce);
        $handle = @fopen($file, 'x');
        if ($handle === false) {
            throw file_exists($file) ? new Refused('repeated') : Refused::cannotSave();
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
        $handle = @fopen($this->file('rate'), 'c+');
        if ($handle === false || !flock($handle, LOCK_EX)) {
            throw Refused::cannotSave();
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
            throw Refused::cannotSave();
        }
        return $count <= self::REQUESTS_PER_MINUTE;
    }

    /**
     * Adds a line to the log. The words must be the agent's own, or checked
     * already, because anyone can send a request.
     */
    public function log(string $result, string $operation = '', string $run = ''): void
    {
        $file = $this->file('agent-log');
        $size = @filesize($file);
        if ($size !== false && $size > self::LOG_BYTES) {
            @rename($file, $this->file('agent-log-old'));
            clearstatcache();
            $size = false;
        }
        $line = rtrim(gmdate('Y-m-d\TH:i:s\Z') . " $result $operation $run") . "\n";
        @file_put_contents($file, ($size ? '' : PrivateFile::GUARD) . $line, FILE_APPEND | LOCK_EX);
    }
}

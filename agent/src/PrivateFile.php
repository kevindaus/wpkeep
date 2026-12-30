<?php

namespace WPKeep\Agent;

/**
 * A file that may lie in a folder visitors can reach. It ends in .php and its
 * first line stops PHP, so whoever opens it gets an empty "not found". The
 * agent reads it as text and never runs it.
 */
final class PrivateFile
{
    const GUARD = "<?php http_response_code(404); exit; __halt_compiler();\n";

    /** Null if there is no such file, or it isn't one of ours. */
    public static function readJson(string $path): ?array
    {
        $text = @is_file($path) ? @file_get_contents($path) : false;
        if ($text === false || strncmp($text, self::GUARD, strlen(self::GUARD)) !== 0) {
            return null;
        }
        $data = json_decode(substr($text, strlen(self::GUARD)), true);
        return is_array($data) ? $data : null;
    }

    /** Whoever reads the file meanwhile sees the old one or the new one, never half of it. */
    public static function writeJson(string $path, array $data): void
    {
        $text = self::GUARD . json_encode($data, JSON_UNESCAPED_SLASHES);
        $new = $path . '-' . Signing::encode(random_bytes(9)) . '.php';
        $handle = @fopen($new, 'x');
        if ($handle === false) {
            throw Refused::cannotSave();
        }
        @chmod($new, 0600);
        $written = fwrite($handle, $text);
        if (!fclose($handle) || $written !== strlen($text) || !@rename($new, $path)) {
            @unlink($new);
            throw Refused::cannotSave();
        }
    }
}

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
    public static function read(string $path): ?string
    {
        $text = is_file($path) ? file_get_contents($path) : false;
        if ($text === false || strncmp($text, self::GUARD, strlen(self::GUARD)) !== 0) {
            return null;
        }
        return substr($text, strlen(self::GUARD));
    }

    public static function readJson(string $path): ?array
    {
        $data = json_decode(self::read($path) ?? '', true);
        return is_array($data) ? $data : null;
    }
}

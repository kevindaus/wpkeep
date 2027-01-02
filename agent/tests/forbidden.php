<?php
/**
 * Fails if the agent calls a function that isn't on this list, or could run
 * something that a request brought along. Adding a function here is a security
 * decision. Needs PHP 8.
 */

const ALLOWED = [
    'abs', 'array_filter', 'array_flip', 'array_merge', 'array_values', 'base64_decode', 'base64_encode', 'basename', 'chmod', 'class_exists', 'clearstatcache',
    'count', 'define', 'defined', 'dirname', 'error_get_last', 'extension_loaded', 'fclose', 'file_exists',
    'file_get_contents', 'file_put_contents', 'filemtime', 'fileperms', 'filesize', 'flock', 'fopen', 'ftruncate', 'function_exists', 'fwrite',
    'gmdate', 'hash', 'hash_equals', 'header', 'header_remove', 'headers_list', 'http_response_code', 'implode',
    'in_array', 'ini_set', 'intdiv', 'is_array', 'is_dir', 'is_file', 'is_int', 'is_object', 'is_string',
    'json_decode', 'json_encode', 'ksort', 'mkdir', 'ob_end_clean', 'ob_get_level', 'ob_start', 'opcache_invalidate', 'pack', 'preg_match',
    'random_bytes', 'realpath', 'register_shutdown_function', 'rename', 'rewind', 'rmdir', 'rtrim', 'scandir',
    'sodium_crypto_sign_detached', 'sodium_crypto_sign_keypair', 'sodium_crypto_sign_secretkey',
    'sodium_crypto_sign_verify_detached', 'str_repeat', 'stream_get_contents', 'stripos', 'strlen', 'strncmp',
    'strpos', 'strtolower', 'strtr', 'substr', 'time', 'touch', 'trim', 'unlink', 'version_compare',
    // The agent's own
    'isrecent',
    // WordPress
    'get_option', 'get_plugins', 'get_site_transient', 'is_blog_installed', 'is_multisite', 'is_plugin_active',
    'remove_action', 'wp_get_themes',
];

/** @return string[] What is wrong with this code. */
function problems(string $code): array
{
    $tokens = array_values(array_filter(
        PhpToken::tokenize($code),
        fn($token) => !$token->is([T_WHITESPACE, T_COMMENT, T_DOC_COMMENT])
    ));
    $problems = [];
    $names = [T_STRING, T_NAME_QUALIFIED, T_NAME_FULLY_QUALIFIED];
    foreach ($tokens as $i => $token) {
        $before = $tokens[$i - 1] ?? null;
        $next = $tokens[$i + 1] ?? null;
        $say = function (string $what) use (&$problems, $token) {
            $problems[] = "line $token->line: $what";
        };
        if ($token->is([T_EVAL, '`', T_GOTO, T_INLINE_HTML, T_CLOSE_TAG])) {
            $say($token->text);
        }
        if ($token->is($names) && $next?->is('(')
            && !$before?->is([T_FUNCTION, T_OBJECT_OPERATOR, T_NULLSAFE_OBJECT_OPERATOR, T_DOUBLE_COLON, T_NEW])
            && !in_array(ltrim(strtolower($token->text), '\\'), ALLOWED, true)) {
            $say("$token->text() isn't on the list");
        }
        // A name that is only known when the code runs.
        if ($next?->is('(') && $token->is([T_VARIABLE, ']', '}', ')', T_CONSTANT_ENCAPSED_STRING])) {
            $say('calls a name that is not fixed');
        }
        if ($token->is(T_NEW) && !$next?->is([...$names, T_STATIC])
            || $token->is(T_DOUBLE_COLON) && ($before?->is(T_VARIABLE) || $next?->is([T_VARIABLE, '{']))
                && !($next?->is(T_VARIABLE) && !($tokens[$i + 2] ?? null)?->is('('))
            || $token->is(T_OBJECT_OPERATOR) && $next?->is([T_VARIABLE, '{'])
            || $token->is('$')) {
            $say('uses a name that is not fixed');
        }
        // As in array_map('exec', ...).
        $isKey = $next?->is(T_DOUBLE_ARROW)
            || $before?->is('[') && $next?->is(']') && ($tokens[$i - 2] ?? null)?->is([T_VARIABLE, ']']);
        if ($token->is(T_CONSTANT_ENCAPSED_STRING) && !$isKey) {
            $text = ltrim(strtolower(trim($token->text, '\'"')), '\\');
            if (function_exists($text) && !in_array($text, ALLOWED, true)) {
                $say("names the function $text");
            }
        }
        if ($token->is([T_INCLUDE, T_INCLUDE_ONCE, T_REQUIRE, T_REQUIRE_ONCE])) {
            for ($j = $i + 1; !$tokens[$j]->is(';'); $j++) {
                if (!$tokens[$j]->is([T_DIR, T_STRING, T_CONSTANT_ENCAPSED_STRING, '.']) || $tokens[$j + 1]->is('(')) {
                    $say('loads a file whose name is not fixed');
                    break;
                }
            }
        }
    }
    return $problems;
}

// Proves that the check itself works.
$bad = [
    'eval($a);', 'echo `ls`;', 'exec($a);', '\\exec($a);', 'System($a);', 'unserialize($a);', '$a($b);', '$a["x"]($b);',
    '(fn() => 1)();', '"exec"($a);', 'new $a();', '$a::run();', 'X::$a();', '$b->$a();', 'array_filter($a, "exec");',
    'call_user_func($a);', 'require $a;', 'require __DIR__ . $a;', 'include_once "a" . $b . ".php";', 'curl_init();',
    'assert($a);', '$$a = 1;', 'require X . strtolower("a");', 'fsockopen($a);',
    '$a = ["exec"];',
];
foreach ($bad as $code) {
    if (!problems("<?php $code")) {
        fwrite(STDERR, "The check misses: $code\n");
        exit(1);
    }
}

$found = 0;
$folder = dirname(__DIR__);
foreach ([...glob("$folder/*.php"), ...glob("$folder/src/*.php")] as $file) {
    foreach (problems(file_get_contents($file)) as $problem) {
        fwrite(STDERR, "$file, $problem\n");
        $found++;
    }
}
exit($found ? 1 : 0);

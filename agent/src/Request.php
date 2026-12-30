<?php

namespace WPKeep\Agent;

/**
 * A request that WPKeep signed. Everything is checked before WordPress starts,
 * the cheap things first.
 */
final class Request
{
    const PROTOCOL = '1';
    const MOST_BYTES = 1000000;
    const CLOCK_DIFFERENCE = 120;

    /** @var string */
    public $nonce;
    /** @var string */
    public $body;
    /** @var string The key it was signed with. */
    public $key;

    /** @param array $server What the web server says about the request. */
    public static function check(array $server, Settings $settings, State $state): self
    {
        if (!self::isHttps($server)) {
            throw new Refused('not https');
        }
        $path = (string) ($server['REQUEST_URI'] ?? '');
        if (($server['REQUEST_METHOD'] ?? '') !== 'POST' || strpos($path, '?') !== false) {
            throw new Refused('not a post');
        }
        if ((int) ($server['CONTENT_LENGTH'] ?? 0) > self::MOST_BYTES) {
            throw new Refused('too large');
        }

        if (($server['HTTP_X_WPKEEP_PROTOCOL'] ?? '') !== self::PROTOCOL) {
            throw new Refused('protocol');
        }
        if (!hash_equals($settings->agent, (string) ($server['HTTP_X_WPKEEP_AGENT'] ?? ''))) {
            throw new Refused('agent');
        }

        $timestamp = (string) ($server['HTTP_X_WPKEEP_TIMESTAMP'] ?? '');
        if (!preg_match('/^[1-9][0-9]{9}$/D', $timestamp)
            || abs(time() - (int) $timestamp) > self::CLOCK_DIFFERENCE) {
            throw new Refused('time');
        }

        $request = new self();
        $request->nonce = (string) ($server['HTTP_X_WPKEEP_NONCE'] ?? '');
        $signature = Signing::decode((string) ($server['HTTP_X_WPKEEP_SIGNATURE'] ?? ''));
        if (strlen(Signing::decode($request->nonce)) !== 16 || strlen($signature) !== Signing::SIGNATURE_BYTES) {
            throw new Refused('format');
        }
        $body = file_get_contents('php://input', false, null, 0, self::MOST_BYTES + 1);
        if ($body === false || strlen($body) > self::MOST_BYTES) {
            throw new Refused('too large');
        }
        $request->body = $body;
        $text = Signing::requestText('POST', $path, $settings->agent, $timestamp, $request->nonce, $body);
        foreach ($settings->appKeys as $key) {
            if (Signing::verify($signature, $text, $key)) {
                $request->key = $key;
                break;
            }
        }
        if ($request->key === null) {
            throw new Refused('signature');
        }

        $state->useOnce((int) $timestamp, $request->nonce);
        return $request;
    }

    /**
     * WPKeep only ever connects over HTTPS and checks the certificate itself.
     * This stops anything else early. Behind a proxy PHP sees only the
     * proxy's word for it.
     */
    private static function isHttps(array $server): bool
    {
        return in_array(strtolower((string) ($server['HTTPS'] ?? '')), ['on', '1'], true)
            || ($server['SERVER_PORT'] ?? '') === '443'
            || strtolower((string) ($server['HTTP_X_FORWARDED_PROTO'] ?? '')) === 'https';
    }
}

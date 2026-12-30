<?php

namespace WPKeep\Agent;

/**
 * Ed25519 signatures, by PHP's sodium library or by the copy of it that comes
 * with WordPress.
 *
 * Each signed text starts with its purpose and has one value on each line. No
 * value can hold a line break, so no two requests give the same text.
 */
final class Signing
{
    const PUBLIC_KEY_BYTES = 32;
    const SECRET_KEY_BYTES = 64;
    const SIGNATURE_BYTES = 64;

    public static function requestText(
        string $method,
        string $path,
        string $agent,
        string $timestamp,
        string $nonce,
        string $body
    ): string {
        return implode("\n", [
            'WPKEEP-REQUEST-V1',
            $method,
            $path,
            $agent,
            $timestamp,
            $nonce,
            hash('sha256', $body),
        ]);
    }

    public static function answerText(string $agent, string $nonce, string $body): string
    {
        return implode("\n", ['WPKEEP-ANSWER-V1', $agent, $nonce, hash('sha256', $body)]);
    }

    /** What WPKeep signs with a new key, to prove that it has it. */
    public static function keyText(string $agent, string $key): string
    {
        return implode("\n", ['WPKEEP-KEY-V1', $agent, $key]);
    }

    public static function verify(string $signature, string $text, string $publicKey): bool
    {
        if (strlen($signature) !== self::SIGNATURE_BYTES || strlen($publicKey) !== self::PUBLIC_KEY_BYTES) {
            return false;
        }
        if (self::hasSodium()) {
            return sodium_crypto_sign_verify_detached($signature, $text, $publicKey);
        }
        try {
            return \ParagonIE_Sodium_Compat::crypto_sign_verify_detached($signature, $text, $publicKey);
        } catch (\Exception $error) {
            // It complains about some wrong signatures instead of saying no.
            return false;
        }
    }

    public static function sign(string $text, string $secretKey): string
    {
        if (self::hasSodium()) {
            return sodium_crypto_sign_detached($text, $secretKey);
        }
        return \ParagonIE_Sodium_Compat::crypto_sign_detached($text, $secretKey);
    }

    /** The second half of it is the public key. */
    public static function newSecretKey(): string
    {
        if (self::hasSodium()) {
            return sodium_crypto_sign_secretkey(sodium_crypto_sign_keypair());
        }
        return \ParagonIE_Sodium_Compat::crypto_sign_secretkey(\ParagonIE_Sodium_Compat::crypto_sign_keypair());
    }

    /** Base64 for addresses and headers, without the "=" at the end. */
    public static function encode(string $bytes): string
    {
        return rtrim(strtr(base64_encode($bytes), '+/', '-_'), '=');
    }

    public static function decode(string $text): string
    {
        $bytes = base64_decode(strtr($text, '-_', '+/'), true);
        // Each value has one spelling only.
        return $bytes !== false && self::encode($bytes) === $text ? $bytes : '';
    }

    private static function hasSodium(): bool
    {
        if (extension_loaded('sodium')) {
            return true;
        }
        if (!class_exists('ParagonIE_Sodium_Compat', false)) {
            if (!is_file(WPKEEP_SITE . '/wp-includes/sodium_compat/autoload.php')) {
                throw new Refused('no sodium');
            }
            require_once WPKEEP_SITE . '/wp-includes/sodium_compat/autoload.php';
        }
        return false;
    }
}

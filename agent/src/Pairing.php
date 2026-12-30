<?php

namespace WPKeep\Agent;

/**
 * The agent's own key, and the site it was paired with. The key is made on the
 * site by the first signed request, so no file that travels ever holds it.
 */
final class Pairing
{
    /** @var State */
    private $state;
    /** @var string|null The key this agent signs its answers with. */
    private $secretKey;
    /** @var array|null The site's address and database, once they are known. */
    private $site;
    /** @var bool */
    private $complete = false;

    public function __construct(State $state)
    {
        $this->state = $state;
        $saved = $state->read('keys');
        if ($saved !== null) {
            $this->secretKey = Settings::key($saved, 'secretKey', Signing::SECRET_KEY_BYTES);
            $this->site = is_array($saved['site'] ?? null) ? $saved['site'] : null;
            $this->complete = ($saved['paired'] ?? null) === true && $this->site !== null;
        }
    }

    /** Whether the user confirmed that this is the right site. */
    public function isComplete(): bool
    {
        return $this->complete;
    }

    public function isRevoked(): bool
    {
        return $this->state->read('revoked') !== null;
    }

    public function secretKey(): string
    {
        if ($this->secretKey === null) {
            $this->secretKey = Signing::newSecretKey();
            // Two first requests at once make two keys. Each answer is signed
            // with its own, and pairing goes on only with the one that stayed.
            $this->save();
        }
        return $this->secretKey;
    }

    public function publicKey(): string
    {
        return substr($this->secretKey(), Signing::PUBLIC_KEY_BYTES);
    }

    /** Notes which site this is. The user has to agree to it. */
    public function setSite(array $site): void
    {
        $this->site = $site;
        $this->save();
    }

    /** False if the agent hasn't said yet which site this is. */
    public function complete(): bool
    {
        if ($this->site === null) {
            return false;
        }
        if (!$this->complete) {
            $this->complete = true;
            $this->save();
        }
        return true;
    }

    /** Whether this is still the site that the user agreed to. */
    public function isFor(array $site): bool
    {
        return $this->site !== null
            && self::address($this->site) === self::address($site)
            && ($this->site['database_hash'] ?? null) === $site['database_hash'];
    }

    /** Moving to HTTPS doesn't make it another site. */
    private static function address(array $site): string
    {
        $address = strtolower(rtrim((string) ($site['home_url'] ?? ''), '/'));
        return strpos($address, 'http://') === 0 ? 'https://' . substr($address, 7) : $address;
    }

    private function save(): void
    {
        $this->state->write('keys', [
            'secretKey' => Signing::encode((string) $this->secretKey),
            'site' => $this->site,
            'paired' => $this->complete,
        ]);
    }
}

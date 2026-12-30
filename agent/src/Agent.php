<?php

namespace WPKeep\Agent;

/** Takes one request and gives one answer. */
final class Agent
{
    /** @var string */
    private $folder;
    /** @var State */
    private $state;

    public function __construct(string $folder)
    {
        $this->folder = $folder;
        $this->state = new State($folder);
    }

    public function answer(): void
    {
        try {
            $settings = Settings::read($this->folder);
            $request = Request::check($_SERVER, $settings, $this->state);
            // Counted after the signature, so that nobody else can use it up.
            $withinLimit = $this->state->withinLimit();
        } catch (\Throwable $error) {
            // A mistake in the agent must never let a request through either.
            $this->state->log('refused: ' . ($error instanceof Refused ? $error->getMessage() : 'error'));
            // The same for every reason, so that a stranger learns nothing.
            $this->send(401, '', []);
            return;
        }

        $answer = $withinLimit ? $this->run($settings, $request->body) : self::error('RATE_LIMITED');
        $body = json_encode($answer, JSON_UNESCAPED_SLASHES | JSON_INVALID_UTF8_SUBSTITUTE);
        $text = Signing::answerText($settings->agent, $request->nonce, $body);
        $this->send(200, $body, [
            'Content-Type: application/json',
            'X-WPKeep-Signature: ' . Signing::encode(Signing::sign($text, $settings->ownSecretKey)),
        ]);
    }

    private function run(Settings $settings, string $body): array
    {
        $asked = json_decode($body, true, 32);
        $operation = $asked['op'] ?? null;
        $version = $asked['version'] ?? null;
        $run = $asked['runId'] ?? null;
        if (!is_string($operation) || !preg_match('/^[a-z][a-z_.]{0,63}$/D', $operation)
            || !is_int($version)
            || !is_string($run) || !preg_match('/^[0-9a-f-]{36}$/D', $run)
            || !is_array($asked['input'] ?? null)) {
            $this->state->log('INVALID_INPUT');
            return self::error('INVALID_INPUT');
        }
        if (!in_array($operation, $settings->grants, true)) {
            $answer = self::error('NOT_GRANTED');
        } else {
            $output = Operations::run($operation, $version);
            // WPKeep and the agent have different versions.
            $answer = $output === null ? self::error('AGENT_INCOMPATIBLE') : ['ok' => true, 'output' => $output];
        }
        $this->state->log($answer['error'] ?? 'ok', $operation, $run);
        return $answer;
    }

    private static function error(string $code): array
    {
        return ['ok' => false, 'error' => $code];
    }

    /** @param string[] $headers */
    private function send(int $status, string $body, array $headers): void
    {
        while (ob_get_level() > 0 && ob_end_clean()) {
            // Whatever was printed so far isn't part of the answer.
        }
        http_response_code($status);
        header_remove('X-Powered-By');
        header('Cache-Control: no-store');
        foreach ($headers as $header) {
            header($header);
        }
        header('Content-Length: ' . strlen($body));
        echo $body;
    }
}

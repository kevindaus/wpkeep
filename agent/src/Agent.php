<?php

namespace WPKeep\Agent;

/** Takes one request and gives one answer. */
final class Agent
{
    /** @var string */
    private $folder;
    /** @var State */
    private $state;
    /** @var Settings */
    private $settings;
    /** @var Request */
    private $request;
    /** @var string */
    private $operation = '';
    /** @var string */
    private $run = '';
    /** @var bool */
    private $answered = false;
    /** @var string|null Memory for the last words after PHP ran out of it. */
    private $reserve;

    public function __construct(string $folder)
    {
        $this->folder = $folder;
        $this->state = new State($folder);
    }

    /** Returns only if WordPress has to start now. */
    public function receive(): void
    {
        try {
            $this->settings = Settings::read($this->folder);
            $this->request = Request::check($_SERVER, $this->settings, $this->state);
            // Counted after the signature, so that nobody else can use it up.
            $withinLimit = $this->state->withinLimit();
        } catch (\Throwable $error) {
            // A mistake in the agent must never let a request through either.
            $this->state->log('refused: ' . ($error instanceof Refused ? $error->getMessage() : 'error'));
            // The same for every reason, so that a stranger learns nothing.
            $this->send(401, '', []);
        }
        if (!$withinLimit) {
            $this->fail('RATE_LIMITED');
        }

        $asked = json_decode($this->request->body, true, 32);
        $operation = $asked['op'] ?? null;
        $version = $asked['version'] ?? null;
        $run = $asked['runId'] ?? null;
        if (!is_string($operation) || !preg_match('/^[a-z][a-z_.]{0,63}$/D', $operation)
            || !is_int($version)
            || !is_string($run) || !preg_match('/^[0-9a-f-]{36}$/D', $run)
            || !is_array($asked['input'] ?? null)) {
            $this->fail('INVALID_INPUT');
        }
        $this->operation = $operation;
        $this->run = $run;
        if (!in_array($operation, $this->settings->grants, true)) {
            $this->fail('NOT_GRANTED');
        }
        $needs = Operations::needs($operation, $version);
        if ($needs === null) {
            // WPKeep and the agent have different versions.
            $this->fail('AGENT_INCOMPATIBLE');
        }
        // No operation takes any input yet.
        if ($asked['input'] !== []) {
            $this->fail('INVALID_INPUT');
        }
        if ($needs === '') {
            $this->succeed(Operations::run($operation, $this->settings->grants));
        }

        $this->reserve = str_repeat(' ', 500000);
        // The first one to register runs first, and the answer ends PHP. So
        // no plugin gets to add to it.
        register_shutdown_function(function () {
            $this->reserve = null;
            if (!$this->answered) {
                $this->stoppedEarly();
            }
            exit;
        });
        $problem = WordPress::prepare($needs);
        if ($problem !== null) {
            $this->failToStart($problem);
        }
    }

    /** WordPress has started. */
    public function finish(): void
    {
        WordPress::started();
        try {
            $output = Operations::run($this->operation, $this->settings->grants);
        } catch (\Throwable $error) {
            $this->fail('WORDPRESS_ERROR', WordPress::explain(
                E_ERROR,
                $error->getMessage(),
                $error->getFile(),
                $error->getLine()
            ));
        }
        $this->succeed($output);
    }

    private function stoppedEarly(): void
    {
        if ($this->operation === 'site.check' && WordPress::redirected()) {
            $this->succeed(['problem' => null]);
        }
        $this->failToStart(WordPress::whyItStopped());
    }

    private function failToStart(array $why): void
    {
        if ($this->operation === 'site.check') {
            // This is what was asked.
            $this->succeed(['problem' => $why]);
        }
        $this->fail('WORDPRESS_ERROR', $why);
    }

    private function succeed(array $output): void
    {
        $this->answer('ok', ['ok' => true, 'output' => $output]);
    }

    private function fail(string $code, ?array $detail = null): void
    {
        $this->answer($code, ['ok' => false, 'error' => $code] + ($detail === null ? [] : ['detail' => $detail]));
    }

    private function answer(string $result, array $answer): void
    {
        $this->state->log($result, $this->operation, $this->run);
        $body = json_encode($answer, JSON_UNESCAPED_SLASHES | JSON_INVALID_UTF8_SUBSTITUTE);
        $text = Signing::answerText($this->settings->agent, $this->request->nonce, $body);
        $this->send(200, $body, [
            'Content-Type: application/json',
            'X-WPKeep-Signature: ' . Signing::encode(Signing::sign($text, $this->settings->ownSecretKey)),
        ]);
    }

    /** @param string[] $headers */
    private function send(int $status, string $body, array $headers): void
    {
        $this->answered = true;
        while (ob_get_level() > 0 && ob_end_clean()) {
            // Whatever was printed so far isn't part of the answer.
        }
        // Cookies and redirects of plugins aren't either.
        header_remove();
        http_response_code($status);
        header('Cache-Control: no-store');
        foreach ($headers as $header) {
            header($header);
        }
        header('Content-Length: ' . strlen($body));
        echo $body;
        exit;
    }
}

<?php

namespace WPKeep\Agent;

/** Takes one request and gives one answer. */
final class Agent
{
    /** @var string */
    private $folder;
    /** @var State */
    private $state;
    /** @var Pairing */
    private $pairing;
    /** @var Settings */
    private $settings;
    /** @var Request */
    private $request;
    /** @var string */
    private $operation = '';
    /** @var string */
    private $run = '';
    /** @var array */
    private $input = [];
    /** @var Update */
    private $update;
    /** @var bool */
    private $answered = false;
    /** @var string|null Memory for the last words after PHP ran out of it. */
    private $reserve;

    public function __construct(string $folder)
    {
        $this->folder = $folder;
        $this->state = new State($folder);
        $this->update = new Update($folder, $this->state);
    }

    /** Returns only if WordPress has to start now. */
    public function receive(): void
    {
        try {
            $this->pairing = new Pairing($this->state);
            $this->settings = Settings::read($this->folder, $this->pairing);
            $this->request = Request::check($_SERVER, $this->settings, $this->state);
            // Counted after the signature, so that nobody else can use it up.
            $withinLimit = $this->state->withinLimit();
            // Makes one for the first request, so that its answer is signed.
            $this->pairing->secretKey();
            if ($this->request->key !== $this->settings->appKeys[0]) {
                $this->pairing->useKey($this->request->key);
            }
            $this->update->tidy();
        } catch (\Throwable $error) {
            // A mistake in the agent must never let a request through either.
            $this->state->log('refused: ' . ($error instanceof Refused ? $error->getMessage() : 'error'));
            $this->refuse($error instanceof Refused && $error->cannotSave);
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
        if (!Operations::isAllowed($operation, $this->settings, $this->pairing)) {
            $this->fail('NOT_GRANTED');
        }
        $needs = Operations::needs($operation, $version);
        if ($needs === null) {
            // WPKeep and the agent have different versions.
            $this->fail('AGENT_INCOMPATIBLE');
        }
        if (!Operations::takes($operation, $asked['input'])) {
            $this->fail('INVALID_INPUT');
        }
        $this->input = $asked['input'];
        if ($operation === 'agent.revoke') {
            $this->remove();
        }
        if ($needs === '') {
            $this->run();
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
            if (!in_array($this->operation, Operations::ON_ANOTHER_SITE, true)
                && !$this->pairing->isFor(Operations::identify())) {
                $this->fail('IDENTITY_MISMATCH');
            }
            $this->run();
        } catch (\Throwable $error) {
            $this->fail('WORDPRESS_ERROR', WordPress::explain(
                E_ERROR,
                $error->getMessage(),
                $error->getFile(),
                $error->getLine()
            ));
        }
    }

    private function run(): void
    {
        try {
            $output = Operations::run($this->operation, $this->input, $this->settings, $this->pairing, $this->update);
        } catch (Refused $error) {
            if ($error->cannotSave) {
                $this->fail('FILESYSTEM_ERROR');
            }
            $this->fail('UPDATE_FAILED', ['reason' => $error->getMessage()]);
        }
        $this->succeed($output);
    }

    private function remove(): void
    {
        try {
            $gone = Removal::run($this->folder, $this->state);
        } catch (Refused $error) {
            $this->fail('FILESYSTEM_ERROR');
        }
        $this->succeed(['gone' => $gone]);
    }

    /** The same for every reason, so that a stranger learns nothing. */
    private function refuse(bool $cannotSave): void
    {
        // Only a request with WPKeep's signature gets to know this.
        $this->send(401, '', $cannotSave ? ['X-WPKeep-Problem: cannot-save'] : []);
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
        $signature = Signing::sign($text, $this->pairing->secretKey());
        $headers = ['Content-Type: application/json', 'X-WPKeep-Signature: ' . Signing::encode($signature)];
        if (!$this->pairing->isComplete()) {
            // WPKeep doesn't know it yet.
            $headers[] = 'X-WPKeep-Key: ' . Signing::encode($this->pairing->publicKey());
        }
        $this->send(200, $body, $headers);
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

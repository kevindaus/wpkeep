<?php

namespace WPKeep\Agent;

/**
 * Replaces the agent's own code with a newer, signed version. This is the only
 * code that the agent ever writes.
 *
 * The new version arrives in "incoming" and is tried there, while the old one
 * stays in use in "src". Then "src" becomes "previous", from where WPKeep can
 * bring it back.
 */
final class Update
{
    /** @var string */
    private $folder;
    /** @var State */
    private $state;

    public function __construct(string $folder, State $state)
    {
        $this->folder = $folder;
        $this->state = $state;
    }

    /** Ends an update that WPKeep didn't finish. */
    public function tidy(): void
    {
        if (!is_dir($this->folder . '/src')) {
            @rename($this->folder . '/previous', $this->folder . '/src');
            $this->forget();
        }
        foreach (['incoming', 'previous'] as $version) {
            if (@is_dir($this->folder . '/' . $version) && !isRecent($version)) {
                $this->delete($version);
            }
        }
    }

    /** @throws Refused */
    public function begin(string $list, string $signature): array
    {
        Release::check($this->folder, $list, $signature);
        if (!$this->delete('incoming') || !$this->delete('previous') || !@mkdir($this->folder . '/incoming', 0755)) {
            throw Refused::cannotSave();
        }
        $this->state->write('update', ['list' => $list, 'signature' => $signature]);
        return ['begun' => true];
    }

    /**
     * @param array $files Base64, by name.
     * @throws Refused
     */
    public function save(array $files): array
    {
        $release = $this->release();
        foreach ($files as $name => $content) {
            $content = is_string($content) ? (string) base64_decode($content, true) : '';
            if (!isset($release->files[$name]) || !hash_equals($release->files[$name], hash('sha256', $content))) {
                throw new Refused('changed');
            }
            // The name is one from the signed list.
            $handle = @fopen($this->folder . '/incoming/' . $name, 'w');
            if ($handle === false) {
                throw Refused::cannotSave();
            }
            $written = fwrite($handle, $content);
            if (!fclose($handle) || $written !== strlen($content)) {
                throw Refused::cannotSave();
            }
        }
        $this->startClock('incoming');
        $this->forget();
        return ['saved' => true];
    }

    /** @throws Refused */
    public function switch(): array
    {
        $release = $this->release();
        $found = $this->files('incoming');
        if (count($found) !== count($release->files)) {
            throw new Refused('changed');
        }
        foreach ($release->files as $name => $hash) {
            $content = (string) @file_get_contents($this->folder . '/incoming/' . $name);
            if (!hash_equals($hash, hash('sha256', $content))) {
                throw new Refused('changed');
            }
        }
        $this->startClock('src');
        if (!@rename($this->folder . '/src', $this->folder . '/previous')) {
            throw Refused::cannotSave();
        }
        if (!@rename($this->folder . '/incoming', $this->folder . '/src')) {
            @rename($this->folder . '/previous', $this->folder . '/src');
            throw Refused::cannotSave();
        }
        $this->forget();
        return ['switched' => true];
    }

    /** Runs in the previous version. */
    public function undo(): array
    {
        if (!is_dir($this->folder . '/previous')) {
            return ['undone' => false];
        }
        if (is_dir($this->folder . '/src')
            && (!$this->delete('incoming') || !@rename($this->folder . '/src', $this->folder . '/incoming'))) {
            throw Refused::cannotSave();
        }
        if (!@rename($this->folder . '/previous', $this->folder . '/src')) {
            @rename($this->folder . '/incoming', $this->folder . '/src');
            throw Refused::cannotSave();
        }
        $this->forget();
        $this->delete('incoming');
        return ['undone' => true];
    }

    /** From here on, the old version can't be reached any more. */
    public function finish(): array
    {
        $this->state->delete('update');
        $gone = $this->delete('previous');
        return ['finished' => $this->delete('incoming') && $gone];
    }

    /** Also for removing the agent. Answers whether nothing is left. */
    public function delete(string $version): bool
    {
        $folder = $this->folder . '/' . $version;
        foreach ($this->files($version) as $name) {
            Removal::delete($folder . '/' . $name);
        }
        clearstatcache();
        return !@is_dir($folder) || @rmdir($folder);
    }

    private function release(): Release
    {
        $saved = $this->state->read('update');
        if ($saved === null || !is_dir($this->folder . '/incoming')) {
            throw new Refused('changed');
        }
        // Checked each time, so that this file needs no trust.
        return Release::check($this->folder, (string) ($saved['list'] ?? ''), (string) ($saved['signature'] ?? ''));
    }

    /** @return string[] */
    private function files(string $version): array
    {
        return array_values(array_filter(@scandir($this->folder . '/' . $version) ?: [], static function ($name) {
            return $name !== '.' && $name !== '..';
        }));
    }

    private function startClock(string $version): void
    {
        if (!@touch($this->folder . '/' . $version)) {
            throw Refused::cannotSave();
        }
    }

    /**
     * PHP may keep the code of a file in memory for as long as it runs. The
     * files moved, so what it knows about these names is wrong now.
     */
    private function forget(): void
    {
        clearstatcache(true);
        if (!function_exists('opcache_invalidate')) {
            return;
        }
        $names = array_flip(array_merge($this->files('src'), $this->files('previous'), $this->files('incoming')));
        foreach ($names as $name => $unused) {
            foreach (['src', 'previous', 'incoming'] as $version) {
                @opcache_invalidate($this->folder . '/' . $version . '/' . $name, true);
            }
        }
    }
}

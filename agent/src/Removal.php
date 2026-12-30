<?php

namespace WPKeep\Agent;

/** Takes the agent off the site. It deletes only files that it knows by name. */
final class Removal
{
    /** The code, with the entry file last. */
    const FILES = [
        '.htaccess', 'src/Agent.php', 'src/Operations.php', 'src/Pairing.php', 'src/PrivateFile.php', 'src/Refused.php',
        'src/Removal.php', 'src/Request.php', 'src/Settings.php', 'src/Signing.php', 'src/State.php',
        'src/WordPress.php', 'agent.php',
    ];

    /**
     * From the first step on, this agent refuses every request, whether the
     * rest works or not. Answers whether nothing is left.
     */
    public static function run(string $folder, State $state): bool
    {
        // Saving can fail when the disk is full, and deleting still works.
        $noted = $state->tryWrite('revoked', []);
        $unlocked = $state->delete('keys');
        $unlocked = self::delete($folder . '/config.php') || $noted && $unlocked;
        if (!$unlocked) {
            throw Refused::cannotSave();
        }
        if (@is_file($folder . '/config.php')) {
            // The note has to stay, or the settings would count again.
            $state->deleteAllBut('revoked');
            return false;
        }
        $gone = $state->deleteAllBut(null);
        foreach (self::FILES as $file) {
            $gone = self::delete($folder . '/' . $file) && $gone;
        }
        @rmdir($folder . '/src');
        return @rmdir($folder) && $gone;
    }

    public static function delete(string $file): bool
    {
        return !@file_exists($file) || @unlink($file);
    }
}

<?php

namespace WPKeep\Agent;

/** Takes the agent off the site. It deletes only its own files and folders. */
final class Removal
{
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
        $update = new Update($folder, $state);
        foreach (['incoming', 'previous', 'src'] as $version) {
            $gone = $update->delete($version) && $gone;
        }
        // The entry file is last, so that nobody finds half an agent.
        foreach (['.htaccess', 'agent.php'] as $file) {
            $gone = self::delete($folder . '/' . $file) && $gone;
        }
        return @rmdir($folder) && $gone;
    }

    public static function delete(string $file): bool
    {
        return !@file_exists($file) || @unlink($file);
    }
}

<?php

namespace WPKeep\Agent;

/** Everything this agent can do. A request picks one by name and can't add any. */
final class Operations
{
    /** Null if there is no such operation. */
    public static function run(string $operation, int $version): ?array
    {
        switch ($operation . ' ' . $version) {
            case 'system.status 1':
                return ['agentVersion' => WPKEEP_AGENT_VERSION, 'phpVersion' => PHP_VERSION];
            default:
                return null;
        }
    }
}

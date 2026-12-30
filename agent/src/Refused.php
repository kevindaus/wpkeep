<?php

namespace WPKeep\Agent;

/** A request that wasn't proven to come from WPKeep. The reason is for the log only. */
final class Refused extends \Exception
{
    /** @var bool Whether the request was signed, but the agent can't save files. */
    public $cannotSave = false;

    public static function cannotSave(): self
    {
        $refused = new self('state not writable');
        $refused->cannotSave = true;
        return $refused;
    }
}

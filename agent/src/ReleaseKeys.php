<?php

namespace WPKeep\Agent;

/**
 * Whoever holds one of these keys can put code on every site with an agent.
 * Each is the middle part of a public key file that ssh-keygen made. A second
 * one is a spare. With none, this agent takes no updates. See
 * docs/agent-releases.md.
 */
final class ReleaseKeys
{
    const KEYS = [
    ];
}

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
        'AAAAC3NzaC1lZDI1NTE5AAAAION9I+86XXgkINvmLjHFUB4a8jYXM4JtrxW+0MpG68ll',
        'AAAAC3NzaC1lZDI1NTE5AAAAIBF3MxkcYzakg1taA+Jb+3pIVFKd+xGAGvdSVLKO+nAV',
    ];
}

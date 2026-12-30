<?php

namespace WPKeep\Agent;

/** A request that wasn't proven to come from WPKeep. The reason is for the log only. */
final class Refused extends \Exception
{
}

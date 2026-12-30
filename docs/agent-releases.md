# Releasing the agent

WPKeep can update the agent on every site. It only does that with code that you signed on your own computer.

**Whoever has the private key can run code on every site with an agent.** It is a different key from the one for updates of the app, and it never goes to GitHub.

## Set up once

You need a clone of the repository, Rust, and `ssh-keygen`, which macOS, Linux and Windows have.

1. Make two keys, outside the repository. Give each a long passphrase of its own when it asks:

   ```sh
   ssh-keygen -t ed25519 -C "WPKeep agent releases" -f ~/wpkeep-agent-release
   ssh-keygen -t ed25519 -C "WPKeep agent releases, spare" -f ~/wpkeep-agent-spare
   ```

2. Put `wpkeep-agent-spare` on a USB stick that you keep somewhere else, and delete it from the computer. Keep both passphrases in a password manager. Back up `wpkeep-agent-release` in the same way.

3. Put the public keys into `agent/src/ReleaseKeys.php`. Each is the middle part of a file that ends in `.pub`, and starts with `AAAA`:

   ```php
   const KEYS = [
       'AAAAC3NzaC1lZDI1NTE5AAAAI...',
       'AAAAC3NzaC1lZDI1NTE5AAAAI...',
   ];
   ```

   Public keys aren't secret. You can also send these two files to someone who does this step.

## Sign a version

1. Raise the version in `agent/src/start.php`. Agents only take a newer one.
2. Read what changed in `agent/` since the last version. Your signature says that you agree with it.
3. Sign it. This asks for the passphrase:

   ```sh
   cargo run -p wpkeep-agent --bin agent-release -- sign ~/wpkeep-agent-release
   cargo run -p wpkeep-agent --bin agent-release -- check
   ```

4. Commit the two files in `agent/release`, and merge them.

The next release of the app brings this version to the sites. Agents accept it for a year. After that, sign it again without changes.

## If a key is lost or stolen

- **Lost:** make a new key, put its public half in place of the lost one, and sign with the spare.
- **Stolen:** do the same at once, and release the app. Each agent stops trusting the stolen key when it gets that version. Until then, a thief also needs WPKeep's own key for a site to send anything to its agent.

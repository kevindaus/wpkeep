# Releasing WPKeep

Publishing a release on GitHub makes every installed copy offer the update. Copies look for one when they start and every four hours, and the user chooses when to install it.

## Set up once

Only the owner of the repository can do this, because it creates the key that installed copies trust.

1. In a clone of the repository, run:

   ```sh
   npm install
   npm run tauri signer generate -- -w ~/wpkeep-update.key
   ```

   Choose a strong password when it asks. This makes `wpkeep-update.key`, which is private, and `wpkeep-update.key.pub`, which is public.

2. Store the private key and its password in a password manager, and keep a second copy somewhere else. **If either is lost, installed copies can never be updated again**, and every user must install WPKeep by hand once more. Never commit the private key or send it to anyone.

3. On GitHub, open **Settings**, then **Environments**, and create an environment named `release`:
   - Under **Required reviewers**, add yourself. Each release then waits for your approval before it is signed.
   - Under **Deployment branches and tags**, choose **Selected branches and tags** and add the tag rule `v*`.
   - Under **Environment secrets**, add `TAURI_SIGNING_PRIVATE_KEY` with the contents of `wpkeep-update.key`, and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` with its password.

4. Put the contents of `wpkeep-update.key.pub` in `src-tauri/tauri.conf.json`, as `plugins.updater.pubkey`. Until then, the app does not look for updates and the release workflow stops with an error.

5. Delete `wpkeep-update.key` from the computer once both copies are safe.

Once the first release has its packages, remove the note in `README.md` that says that the releases page is still empty.

## Make a release

If the agent changed since the last release, [sign it](agent-releases.md) first. The release stops with an error if its code isn't the signed one.

1. Raise `version` under `[workspace.package]` in `Cargo.toml`, run `cargo check` so that `Cargo.lock` follows, and merge that change.
2. On GitHub, create a release from `main` with the tag `v` and the version, such as `v0.2.0`. Its text is what users see in the app.
3. Publish it, and approve the **Sign and publish** job when GitHub asks.

Installed copies offer the update once that job is done.

To try a release first, publish it as a **pre-release**. It gets packages, but no installed copy offers it. Clear the pre-release mark to offer it to everyone.

If a job fails, rerun it from the **Actions** tab. Until it works, installed copies find no update.

## What users notice

- **Windows** warns about an unknown publisher at the first installation, because the installer has no Windows certificate. Updates installed from within the app are not affected.
- **macOS** blocks the first start, because Apple has not checked the app. The user allows it under **System Settings**, **Privacy & Security**. After each update, macOS can ask for permission to use the saved passwords again. A paid Apple developer account removes both.
- **Linux** users need the AppImage, in a folder where they may change files.

## If an update goes wrong

WPKeep copies its database to `wpkeep.db.before-update` just before it installs an update, and removes the copy two weeks later. To go back, quit WPKeep, install the older version, delete `wpkeep.db-wal` and `wpkeep.db-shm` if they exist, and rename the copy to `wpkeep.db`. Changes made since the update are lost.

The files are in `~/.local/share/app.wpkeep.desktop` on Linux, `~/Library/Application Support/app.wpkeep.desktop` on macOS, and `%APPDATA%\app.wpkeep.desktop` on Windows.

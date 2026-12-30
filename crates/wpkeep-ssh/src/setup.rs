//! Replaces a password with a key, like `ssh-copy-id`.
//!
//! This is the only place where WPKeep writes outside a site's folders.

use std::sync::Arc;

use wpkeep_core::{
    connections::HostKeys,
    contracts::{
        CredentialKind, Effect, ErrorCategory, ErrorCode, KeySetup, Lease, Result, RunContext,
        WpKeepError,
    },
};

use crate::{SshConnection, SshSettings, command::Command, keys::stored_key, login::Login};

/// WPKeep only runs commands and moves files, so its key allows nothing else.
/// Servers older than `restrict` know these too. They would ignore the whole
/// line if they didn't.
const LIMITS: &str = "no-port-forwarding,no-agent-forwarding,no-X11-forwarding,no-pty";

const ADDED: &str = "wpkeep-key-added";
const PRESENT: &str = "wpkeep-key-present";

/// Takes the public key, and the whole line for it. It only ever adds to the
/// file. New files are private to the account, and existing ones keep their
/// rights. A missing line end would join two keys and break both.
const ADD_KEY: &str = r#"umask 077
cd && mkdir -p .ssh || exit 1
file=.ssh/authorized_keys
if [ -e "$file" ] && grep -qF -e "$1" "$file"; then echo wpkeep-key-present; exit 0; fi
line=$2
if [ -s "$file" ] && [ -n "$(tail -c 1 "$file")" ]; then
line="
$line"
fi
printf '%s\n' "$line" >>"$file" || exit 1
if command -v restorecon >/dev/null 2>&1; then restorecon -F .ssh "$file" >/dev/null 2>&1; fi
echo wpkeep-key-added"#;

/// Logs in with the password, adds the key, and returns a connection that
/// logged in with the key.
pub async fn set_up_key(
    settings: &SshSettings,
    setup: KeySetup,
    host_keys: &Arc<HostKeys>,
    context: &RunContext,
) -> Result<SshConnection> {
    let KeySetup { password, key } = setup;
    let command = add_key(key.expose())?;
    let with_key = Login::read(Lease {
        kind: CredentialKind::SshPrivateKey,
        secret: key,
    })?;
    let with_password = Login::read(Lease {
        kind: CredentialKind::Password,
        secret: password,
    })?;

    context
        .limit(Effect::Unknown, async {
            let first =
                SshConnection::log_in(&settings.to, with_password, host_keys, context).await?;
            context.step("Adding WPKeep's key to ~/.ssh/authorized_keys, for this account only.");
            let added = add(&first, &command, context).await;
            first.close().await;
            context.step(if added? {
                "Added the key. Its line there ends in \"WPKeep\"."
            } else {
                "The key was already there."
            });
            SshConnection::log_in(&settings.to, with_key, host_keys, context)
                .await
                .map_err(after_adding)
        })
        .await
}

/// Answers whether the key is new to the account.
async fn add(server: &SshConnection, command: &Command, context: &RunContext) -> Result<bool> {
    let output = server.run(command, context).await.map_err(|mut error| {
        // An account that can't run commands got no command.
        if error.code != ErrorCode::Unsupported {
            error.effect = Effect::Unknown;
        }
        error
    })?;
    // Login files can print before and after.
    let text = String::from_utf8_lossy(&output.stdout);
    let said = |word| text.lines().any(|line| line.trim() == word);
    if output.exit_code == Some(0) && said(ADDED) {
        Ok(true)
    } else if output.exit_code == Some(0) && said(PRESENT) {
        Ok(false)
    } else {
        tracing::info!(exit_code = ?output.exit_code, "the key could not be added");
        Err(WpKeepError::new(
            ErrorCode::PermissionDenied,
            Effect::Unknown,
            "This account can't change its ~/.ssh/authorized_keys. Add the login again and save the password, or use a private key file.",
        ))
    }
}

fn after_adding(mut error: WpKeepError) -> WpKeepError {
    error.effect = Effect::Partial;
    if error.code.category() == ErrorCategory::Authentication {
        "The key is in ~/.ssh/authorized_keys, but the server doesn't accept it. Add the login again and save the password, or ask your host how to allow keys."
            .clone_into(&mut error.message);
    }
    error
}

fn add_key(key: &[u8]) -> Result<Command> {
    let unusable = || {
        WpKeepError::harmless(
            ErrorCode::CredentialUnreadable,
            "WPKeep can't use its own key.",
        )
    };
    let public = stored_key(key)?
        .public_key()
        .to_openssh()
        .map_err(|_| unusable())?;
    let encoded = public.split(' ').nth(1).ok_or_else(unusable)?;
    Command::tool("sh")
        .option("-c")
        .option(ADD_KEY)
        .option("wpkeep")
        .value("", encoded)?
        .value("", &format!("{LIMITS} {public}"))
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::{
        fs,
        os::unix::{
            fs::{PermissionsExt, symlink},
            process::CommandExt,
        },
        path::Path,
        process::{Command as Process, Stdio},
    };

    use super::*;
    use crate::keys::new_key;

    /// Runs the command as a server would, with `home` as the home folder.
    fn run(home: &Path, command: &Command) -> (bool, String) {
        let mut child = Process::new("sh")
            .args(["-c", &command.line()])
            .env("HOME", home)
            // The command stops its whole group, which must not be the test's.
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        // Its end would stop the command.
        let _input = child.stdin.take();
        let output = child.wait_with_output().unwrap();
        (
            output.status.success(),
            String::from_utf8(output.stdout).unwrap(),
        )
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn a_key_is_added_once_and_only_for_the_account() {
        let home = tempfile::tempdir().unwrap();
        let key = new_key().unwrap();
        let command = add_key(key.expose()).unwrap();
        assert_eq!(run(home.path(), &command), (true, format!("{ADDED}\n")));

        let folder = home.path().join(".ssh");
        let file = folder.join("authorized_keys");
        assert_eq!((mode(&folder), mode(&file)), (0o700, 0o600));
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.starts_with(&format!("{LIMITS} ssh-ed25519 ")));
        assert!(text.ends_with(" WPKeep\n"));

        assert_eq!(run(home.path(), &command), (true, format!("{PRESENT}\n")));
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
    }

    #[test]
    fn other_keys_and_rights_stay_as_they_are() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join(".ssh");
        let real = home.path().join("keys-elsewhere");
        fs::create_dir(&folder).unwrap();
        fs::write(&real, "# mine\nssh-ed25519 AAAA me").unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o640)).unwrap();
        symlink(&real, folder.join("authorized_keys")).unwrap();

        let command = add_key(new_key().unwrap().expose()).unwrap();
        assert!(run(home.path(), &command).0);
        let text = fs::read_to_string(&real).unwrap();
        assert!(text.starts_with("# mine\nssh-ed25519 AAAA me\nno-port-forwarding,"));
        assert_eq!(text.lines().count(), 3);
        assert_eq!(mode(&real), 0o640);
    }

    #[test]
    fn a_failure_is_noticed() {
        let home = tempfile::tempdir().unwrap();
        fs::write(home.path().join(".ssh"), "not a folder").unwrap();
        let command = add_key(new_key().unwrap().expose()).unwrap();
        let (worked, text) = run(home.path(), &command);
        assert!(!worked);
        assert_eq!(text, "");
    }

    #[test]
    fn every_new_key_is_different() {
        let (one, two) = (new_key().unwrap(), new_key().unwrap());
        assert_ne!(one.expose(), two.expose());
    }
}

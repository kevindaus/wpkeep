//! Puts the files of one plugin or theme back from a backup. They are sent into
//! a folder of their own first, and then take the place of the present ones.

use std::collections::BTreeSet;

use wpkeep_core::{
    contracts::{
        BackupSource, Effect, ErrorCode, Progress, Result, RunContext, RunId, WpKeepError,
    },
    operations::{NoInput, PutBackInput},
};

use crate::{
    SshConnection,
    backup::path_inside,
    changes::{Kind, after_a_change, partial},
    restore::{PREPARE, done},
    run::Output,
    wordpress::Site,
};

/// Arguments: the folder of all plugins or themes, what to replace in it, and
/// the folder with what was sent. The exit codes are in `outcome`.
const SWAP: &str = r#"place=$1/$2 new=$3/new/$2 old=$3/old/$2
there() { [ -e "$1" ] || [ -L "$1" ]; }
there "$new" && mkdir "$3/old" || exit 20
# From here on, this folder may hold the only copy of something.
: >"$3/begun" || exit 20
if there "$place" && ! mv -- "$place" "$old"; then
  # Between two disks, this can break off halfway.
  ! there "$old" && exit 20
  exit 30
fi
if ! mv -- "$new" "$place"; then
  rm -rf -- "$place"
  ! there "$old" || mv -- "$old" "$place" || exit 30
  exit 20
fi
rm -rf -- "$3""#;

impl Site {
    pub async fn put_one_back(
        &self,
        kind: Kind,
        wanted: &PutBackInput,
        source: &dyn BackupSource,
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<NoInput> {
        self.refuse_a_network(connection, context).await?;
        // Its folder is shared with others.
        if kind == Kind::Theme && wanted.name.contains('/') {
            return Err(WpKeepError::harmless(
                ErrorCode::Unsupported,
                "This theme is in a folder with others. WPKeep can't put those back yet.",
            ));
        }
        let folders = self.folders(connection, context).await?;
        let place = folders.of(kind).ok_or_else(|| {
            WpKeepError::harmless(
                ErrorCode::InvalidResponse,
                "WordPress didn't say where its files are.",
            )
        })?;
        // Backups skip a restore's folder only at the top of what they copy.
        let home = if path_inside(place, &folders.content).is_some() {
            &folders.content
        } else {
            place
        };
        let name = RunId::random().to_string();
        let own = format!("{home}/.wpkeep-restore-{name}");

        let sent = async {
            let prepare = self.shell(PREPARE).value("", &name)?.value("", home)?;
            done(&connection.run(&prepare, context).await?)?;
            self.send_one(&own, source, connection, context).await
        };
        let tidy = || self.tidy_up(&name, BTreeSet::from([home]), connection, context);
        if let Err(error) = sent.await {
            tidy().await;
            return Err(error);
        }

        let swap = self
            .shell(SWAP)
            .value("", place)?
            .value("", wanted.item())?
            .value("", &own)?
            .finishes();
        let output = connection.run(&swap, context).await;
        let result = outcome(&output.map_err(after_a_change)?, &own);
        if let Err(error) = result {
            if error.effect == Effect::None {
                tidy().await;
            }
            return Err(error);
        }
        let now = self.version(kind, &wanted.name, connection, context).await;
        if now.map_err(after_a_change)?.as_ref() == Some(&wanted.version) {
            Ok(NoInput {})
        } else {
            Err(partial(
                "The files from the backup are back, but WordPress doesn't show their version."
                    .to_owned(),
            ))
        }
    }

    async fn send_one(
        &self,
        own: &str,
        source: &dyn BackupSource,
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<()> {
        let missing =
            || WpKeepError::harmless(ErrorCode::InvalidInput, "The backup doesn't have it.");
        context
            .limit(Effect::None, source.next())
            .await?
            .ok_or_else(missing)?;
        let unpack = self.unpack(&format!("{own}/new"))?.receives();
        let mut sent = 0;
        let tell = |size| {
            sent += size as u64;
            context.report(Progress {
                phase: "Sending the old version.".to_owned(),
                done: Some(sent),
                total: None,
            });
        };
        let sending = connection.send(&unpack, source, tell);
        done(&context.limit(Effect::None, sending).await?)?;
        // Nothing of it is used unless the whole backup was intact.
        match context.limit(Effect::None, source.next()).await? {
            None => Ok(()),
            Some(_) => Err(missing()),
        }
    }
}

fn outcome(output: &Output, own: &str) -> Result<()> {
    match output.exit_code {
        Some(0) => Ok(()),
        Some(20) => Err(WpKeepError::harmless(
            ErrorCode::FilesystemError,
            "The server couldn't exchange the files. This account may not write to the site's folders.",
        )),
        Some(30) => Err(partial(format!(
            "The server couldn't exchange the files. What was there before is in {own}/old."
        ))),
        _ => Err(WpKeepError::new(
            ErrorCode::OutcomeUnknown,
            Effect::Unknown,
            "The server stopped while it exchanged the files.",
        )),
    }
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::{fs, path::Path, process::Command};

    use super::SWAP;

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn swap(base: &Path, item: &str) -> Option<i32> {
        let status = Command::new("sh")
            .args(["-c", SWAP, "sh"])
            .args([base.join("it's"), item.into(), base.join("own")])
            .status();
        status.unwrap().code()
    }

    #[test]
    fn the_old_version_takes_the_place_of_the_new_one() {
        for had_one in [true, false] {
            let base = tempfile::tempdir().unwrap();
            let at = |path: &str| base.path().join(path);
            write(&at("it's/other/a.php"), "other");
            if had_one {
                write(&at("it's/a b/added.php"), "new");
            }
            write(&at("own/new/a b/a.php"), "old");
            assert_eq!(swap(base.path(), "a b"), Some(0));
            assert_eq!(fs::read_to_string(at("it's/a b/a.php")).unwrap(), "old");
            assert!(!at("it's/a b/added.php").exists());
            assert!(at("it's/other/a.php").exists());
            assert!(!at("own").exists());
        }
    }

    #[test]
    fn a_failure_leaves_what_was_there() {
        let base = tempfile::tempdir().unwrap();
        let at = |path: &str| base.path().join(path);
        write(&at("it's/a/a.php"), "new");
        fs::create_dir_all(at("own/new")).unwrap();
        // Nothing was sent.
        assert_eq!(swap(base.path(), "a"), Some(20));
        // Something is in the way of the old files.
        write(&at("own/new/a/a.php"), "old");
        write(&at("own/old"), "");
        assert_eq!(swap(base.path(), "a"), Some(20));
        assert_eq!(fs::read_to_string(at("it's/a/a.php")).unwrap(), "new");
    }
}

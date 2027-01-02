//! Puts the WPKeep Agent on a site, and takes it off.

use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use wpkeep_core::contracts::{
    AgentBundle, AgentInstaller, BackupPart, BackupSource, Effect, ErrorCode, InstallMethod,
    InstallReceipt, Result, RunContext, Verification, WpKeepError,
};

use crate::{
    SshConnection,
    command::{Command, Owner},
    find::Place,
    run::Output,
};

/// Makes the folders. It refuses a folder that is there already.
const MAKE: &str = r#"umask 022
mkdir -- "$1" "$1/src" || exit 1"#;
const SAVE: &str = r#"umask 022
cat >"$1""#;
const DELETE: &str = r#"[ -L "$1" ] || [ ! -e "$1" ] || rm -rf -- "$1"
[ ! -e "$1" ]"#;
/// The agent keeps its key beside the website's folder where it can. Nobody
/// knows here which folder that is, so this looks beside each one above.
const DELETE_ALL: &str = r#"[ ! -L "$1/$2" ] || exit 1
rm -rf -- "$1/$2"
folder=$1
while [ -n "$folder" ]; do
folder=${folder%/*}
own=$folder/$2-private
if [ -d "$own" ] && [ ! -L "$own" ]; then rm -rf -- "$own"; fi
[ ! -e "$own" ] || exit 1
done
[ ! -e "$1/$2" ]"#;

pub struct SshInstaller {
    connection: Arc<SshConnection>,
    place: Arc<Place>,
}

impl SshInstaller {
    pub fn new(connection: Arc<SshConnection>, place: Arc<Place>) -> Self {
        Self { connection, place }
    }

    async fn site_folder(&self, context: &RunContext) -> Result<&str> {
        self.place.folder(&self.connection, context).await
    }

    /// Root works as the owner of the site, so that PHP may write to the
    /// agent's folder.
    async fn owner(&self, context: &RunContext) -> Result<Option<Owner>> {
        let folder = self.site_folder(context).await?;
        self.connection.owner_to_use(folder, context).await
    }

    async fn folder(&self, name: &str, context: &RunContext) -> Result<String> {
        check_agent_folder(name)?;
        Ok(format!("{}/{name}", self.site_folder(context).await?))
    }

    async fn send(
        &self,
        folder: &str,
        owner: Option<&Owner>,
        bundle: &AgentBundle,
        context: &RunContext,
    ) -> Result<()> {
        // The agent does nothing without its settings, so they come last.
        let is_last = |file: &str| file == "config.php";
        let (last, first): (Vec<_>, Vec<_>) =
            bundle.files.iter().partition(|(file, _)| is_last(file));
        for (file, content) in first.into_iter().chain(last) {
            check_agent_file(file)?;
            let command = shell(SAVE)
                .value("", &format!("{folder}/{file}"))?
                .owned_by(owner.cloned())
                .receives();
            let source = OneFile::new(content);
            let sending = self.connection.send(&command, &source, |_| {});
            done(&context.limit(Effect::Partial, sending).await?)?;
        }
        Ok(())
    }
}

#[async_trait]
impl AgentInstaller for SshInstaller {
    fn method(&self) -> InstallMethod {
        InstallMethod::Ssh
    }

    async fn install(&self, bundle: &AgentBundle, context: &RunContext) -> Result<InstallReceipt> {
        let folder = self.folder(&bundle.folder, context).await?;
        let owner = self.owner(context).await?;
        context.step(format!("Making the folder {}.", bundle.folder));
        let make = shell(MAKE).value("", &folder)?.owned_by(owner.clone());
        done(&self.connection.run(&make, context).await?)?;

        context.step("Uploading the agent.");
        if let Err(mut error) = self.send(&folder, owner.as_ref(), bundle, context).await {
            let delete = shell(DELETE).value("", &folder)?.owned_by(owner);
            // The usual limits may be over, which is why this has its own.
            let own = RunContext::new(context.run_id, tokio::time::Instant::now() + TIDY_LIMIT);
            let tidy = self.connection.run(&delete, &own).await;
            error.effect = match tidy {
                Ok(output) if output.exit_code == Some(0) => Effect::None,
                _ => Effect::Partial,
            };
            return Err(error);
        }
        Ok(InstallReceipt {
            agent_id: bundle.agent_id,
            folder: bundle.folder.clone(),
        })
    }

    async fn verify(&self, receipt: &InstallReceipt, context: &RunContext) -> Result<Verification> {
        let folder = self.folder(&receipt.folder, context).await?;
        let list =
            shell(r#"cd -- "$1" && find . -type f ! -path './state/*' -exec sha256sum {} +"#)
                .value("", &folder)?
                .owned_by(self.owner(context).await?);
        let output = self.connection.run(&list, context).await?;
        done(&output)?;
        Ok(Verification::Hashes(hashes(&output.stdout)))
    }

    async fn uninstall(&self, receipt: &InstallReceipt, context: &RunContext) -> Result<()> {
        check_agent_folder(&receipt.folder)?;
        context.step(format!("Deleting the folder {}.", receipt.folder));
        let delete = shell(DELETE_ALL)
            .value("", self.site_folder(context).await?)?
            .value("", &receipt.folder)?
            .owned_by(self.owner(context).await?);
        let output = self.connection.run(&delete, context).await;
        let mut result = output.and_then(|output| done(&output));
        if let Err(error) = &mut result {
            error.effect = Effect::Unknown;
        }
        result
    }
}

const TIDY_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);

fn shell(script: &'static str) -> Command {
    Command::tool("sh").option("-c").option(script).option("sh")
}

/// What gets deleted later must never be anything but an agent's folder.
pub fn check_agent_folder(name: &str) -> Result<()> {
    let usual = name.strip_prefix("wpkeep-agent-").is_some_and(|rest| {
        rest.len() >= 8
            && rest
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    });
    usual.then_some(()).ok_or_else(invalid)
}

pub fn check_agent_file(file: &str) -> Result<()> {
    let usual = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_');
    let mut parts = file.split('/');
    parts
        .all(|part| !matches!(part, "" | "." | "..") && part.chars().all(usual))
        .then_some(())
        .ok_or_else(invalid)
}

fn invalid() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::InvalidInput,
        "This isn't the name of an agent's folder or file.",
    )
}

fn done(output: &Output) -> Result<()> {
    if output.exit_code == Some(0) {
        return Ok(());
    }
    tracing::info!(exit_code = ?output.exit_code, "the agent's files could not be changed");
    Err(WpKeepError::harmless(
        ErrorCode::FilesystemError,
        "This account can't change the agent's files in the site's folder, or the disk is full.",
    ))
}

/// Reads what `sha256sum` printed. Login files can print more.
fn hashes(output: &[u8]) -> BTreeMap<String, String> {
    String::from_utf8_lossy(output)
        .lines()
        .filter_map(|line| {
            let (hash, file) = line.split_once("  ./")?;
            let is_hash = hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit());
            is_hash.then(|| (file.to_owned(), hash.to_owned()))
        })
        .collect()
}

/// Gives one small file to [`SshConnection::send`].
struct OneFile(Mutex<VecDeque<Vec<u8>>>);

impl OneFile {
    fn new(content: &[u8]) -> Self {
        Self(Mutex::new(
            content.chunks(16 * 1024).map(<[u8]>::to_vec).collect(),
        ))
    }
}

#[async_trait]
impl BackupSource for OneFile {
    async fn next(&self) -> Result<Option<BackupPart>> {
        Ok(None)
    }

    async fn read(&self) -> Result<Option<Vec<u8>>> {
        let mut parts = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(parts.pop_front())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_agents_own_folder_can_be_named() {
        assert!(check_agent_folder("wpkeep-agent-0a1b2c3d4e5f6071").is_ok());
        for bad in [
            "",
            "wp-content",
            "wpkeep-agent-",
            "wpkeep-agent-abc",
            "wpkeep-agent-../../../x",
            "wpkeep-agent-abcdefgh/..",
            "/wpkeep-agent-abcdefgh",
            "wpkeep-agent-abcdefgh ",
        ] {
            assert!(check_agent_folder(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_file_stays_in_the_agents_folder() {
        for good in [".htaccess", "agent.php", "src/Agent.php"] {
            assert!(check_agent_file(good).is_ok(), "{good}");
        }
        for bad in ["", "/a", "../a", "src/../../a", "a//b", "a b", "a\nb", "."] {
            assert!(check_agent_file(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn hashes_are_found_between_other_lines() {
        let hash = "a".repeat(64);
        let text = format!("Welcome\n{hash}  ./src/A.php\nnot a hash  ./b\n");
        assert_eq!(
            hashes(text.as_bytes()),
            BTreeMap::from([("src/A.php".to_owned(), hash)])
        );
    }
}

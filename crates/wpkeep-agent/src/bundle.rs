//! Makes the files of a new agent for one site.

use std::{
    collections::BTreeMap,
    io::{Cursor, Write},
};

use ed25519_dalek::SigningKey;
use serde_json::json;
use time::OffsetDateTime;
use wpkeep_core::{
    contracts::{AgentBundle, AgentId, ErrorCode, Operation, Result, SecretBytes, WpKeepError},
    operations::{CronStatus, PluginsList, SiteCheck, SiteHealth, SystemInfo, ThemesList},
};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use crate::signing::encode;

/// Stops PHP. The same as in `agent/src/PrivateFile.php`.
const GUARD: &str = "<?php http_response_code(404); exit; __halt_compiler();\n";

macro_rules! code {
    ($($file:literal),* $(,)?) => {
        [$(($file, include_str!(concat!("../../../agent/", $file)))),*]
    };
}

/// The same on every site.
pub(crate) const CODE: [(&str, &str); 17] = code![
    ".htaccess",
    "agent.php",
    "src/Agent.php",
    "src/Operations.php",
    "src/Pairing.php",
    "src/PrivateFile.php",
    "src/Refused.php",
    "src/Release.php",
    "src/ReleaseKeys.php",
    "src/Removal.php",
    "src/Request.php",
    "src/Settings.php",
    "src/Signing.php",
    "src/State.php",
    "src/Update.php",
    "src/WordPress.php",
    "src/start.php",
];

/// An agent that isn't on its site yet.
#[derive(Debug)]
pub struct NewAgent {
    /// Holds nothing secret, so it may travel in any way.
    pub bundle: AgentBundle,
    /// The key that requests to this agent are signed with. Save it as an
    /// `AgentSigningKey` before the files leave this computer.
    pub key: SecretBytes,
}

/// A key that requests are signed with.
#[derive(Debug)]
pub struct NewKey {
    pub secret: SecretBytes,
    pub public: [u8; 32],
}

pub fn new_key() -> Result<NewKey> {
    let secret = SecretBytes::new(random::<32>()?.to_vec());
    let seed = secret.expose().try_into().map_err(|_| no_random())?;
    let public = SigningKey::from_bytes(seed).verifying_key().to_bytes();
    Ok(NewKey { secret, public })
}

/// The agent refuses everything if it isn't paired within a day from `now`.
pub fn new_agent(now: OffsetDateTime) -> Result<NewAgent> {
    let key = new_key()?;
    let agent_id = AgentId::random();
    let name: String = random::<8>()?.iter().map(|b| format!("{b:02x}")).collect();

    let config = json!({
        "agent": agent_id,
        "appKey": encode(&key.public),
        "grants": [SystemInfo::ID, PluginsList::ID, ThemesList::ID, SiteCheck::ID, SiteHealth::ID, CronStatus::ID],
        "made": now.unix_timestamp(),
    });
    let mut files: BTreeMap<_, _> = CODE
        .iter()
        .map(|(file, text)| ((*file).to_owned(), text.as_bytes().to_vec()))
        .collect();
    files.insert(
        "config.php".to_owned(),
        format!("{GUARD}{config}").into_bytes(),
    );
    Ok(NewAgent {
        bundle: AgentBundle {
            agent_id,
            folder: format!("wpkeep-agent-{name}"),
            files,
        },
        key: key.secret,
    })
}

/// For the file manager of a host. It holds the agent's folder.
pub fn agent_zip(bundle: &AgentBundle) -> Result<Vec<u8>> {
    let failed = |_| {
        WpKeepError::harmless(
            ErrorCode::FilesystemError,
            "WPKeep couldn't make the ZIP file.",
        )
    };
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .unix_permissions(0o644);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (file, content) in &bundle.files {
        zip.start_file(format!("{}/{file}", bundle.folder), options)
            .map_err(failed)?;
        zip.write_all(content)
            .map_err(|error| failed(error.into()))?;
    }
    zip.finish().map(Cursor::into_inner).map_err(failed)
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|_| no_random())?;
    Ok(bytes)
}

fn no_random() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::Unsupported,
        "This computer couldn't make a random key.",
    )
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeSet, fs, path::Path};

    use super::*;

    fn agent() -> NewAgent {
        new_agent(OffsetDateTime::UNIX_EPOCH).unwrap()
    }

    #[test]
    fn every_file_of_the_code_is_loaded_and_shipped() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../agent");
        let mut there = BTreeSet::from([".htaccess".to_owned(), "agent.php".to_owned()]);
        for file in fs::read_dir(folder.join("src")).unwrap() {
            let name = file.unwrap().file_name().into_string().unwrap();
            there.insert(format!("src/{name}"));
        }
        let shipped: BTreeSet<_> = CODE.iter().map(|(file, _)| (*file).to_owned()).collect();
        assert_eq!(shipped, there);

        let read = |file| fs::read_to_string(folder.join(file)).unwrap();
        let start = read("src/start.php");
        for file in shipped {
            let Some(name) = file
                .strip_prefix("src/")
                .filter(|name| *name != "start.php")
            else {
                continue;
            };
            assert!(start.contains(&format!("'/{name}'")), "{file}");
        }
        assert!(read("src/PrivateFile.php").contains(GUARD.trim_end()));
    }

    #[test]
    fn the_files_hold_no_secret_and_differ_for_every_site() {
        let (one, other) = (agent(), agent());
        assert_ne!(one.key.expose(), other.key.expose());
        assert_ne!(one.bundle.agent_id, other.bundle.agent_id);
        assert_ne!(one.bundle.folder, other.bundle.folder);
        let secrets = [
            encode(one.key.expose()),
            one.key
                .expose()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
        ];
        for (file, content) in &one.bundle.files {
            let text = String::from_utf8_lossy(content);
            assert!(
                !secrets.iter().any(|secret| text.contains(secret)),
                "{file}"
            );
        }
    }

    #[test]
    fn the_zip_holds_one_folder_with_every_file() {
        let bundle = agent().bundle;
        let zip = agent_zip(&bundle).unwrap();
        let mut zip = zip::ZipArchive::new(Cursor::new(zip)).unwrap();
        assert_eq!(zip.len(), bundle.files.len());
        for (file, content) in &bundle.files {
            let mut entry = zip.by_name(&format!("{}/{file}", bundle.folder)).unwrap();
            let mut found = Vec::new();
            std::io::copy(&mut entry, &mut found).unwrap();
            assert_eq!(&found, content);
        }
    }
}

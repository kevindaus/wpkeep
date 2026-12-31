use std::{collections::BTreeSet, sync::Arc, time::Duration};

use futures_util::{StreamExt, stream};
use tokio::time::{Instant, timeout_at};
use wpkeep_core::{
    connections::HostKeys,
    contracts::{
        AdapterKind, Authentication, ConnectionProfile, Effect, ErrorCode, Result, RunContext,
        WpKeepError,
    },
    operations::{FileEntry, FileKind, LinkLeads},
};
use wpkeep_ssh::SshConnection;

use crate::{
    config_file::wordpress_version,
    files::{Files, start},
};

/// Hosts put sites at most this many folders below where a login starts, such
/// as `applications/name/public_html`.
const DEEPEST: usize = 3;
const MOST_FOLDERS: usize = 400;
const FOLDERS_AT_ONCE: usize = 8;
/// A half answer after this is better than none.
const LOOK_FOR: Duration = Duration::from_secs(20);
const VERSION_FILE: &str = "wp-includes/version.php";
const START_OF_VERSION_FILE: usize = 4096;
/// Large folders that never hold a site of their own.
const SKIPPED: &[&str] = &[
    "wp-admin",
    "wp-content",
    "wp-includes",
    "node_modules",
    "vendor",
    "logs",
    "mail",
    "tmp",
];

/// A folder with WordPress in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundFolder {
    /// Complete, as the settings of a profile want it.
    pub folder: String,
    pub wordpress_version: Option<String>,
}

/// Logs in and looks for WordPress sites below the folder where the login
/// starts. Finding nothing isn't an error, because the user can name the
/// folder.
pub async fn find_sites(
    profile: &ConnectionProfile,
    authentication: &dyn Authentication,
    host_keys: &Arc<HostKeys>,
    context: &RunContext,
) -> Result<Vec<FoundFolder>> {
    if profile.kind != AdapterKind::SFTP {
        return Err(WpKeepError::harmless(
            ErrorCode::InvalidInput,
            "This isn't an SFTP connection.",
        ));
    }
    let connection = SshConnection::open(profile, authentication, host_keys, context).await?;
    let found = context
        .limit(Effect::None, async {
            let session = start(&connection).await?;
            look(&Files::below(session, ".").await?).await
        })
        .await;
    connection.close().await;
    found
}

/// Goes through the folders level by level, so that the most likely ones come
/// first.
async fn look(files: &Files) -> Result<Vec<FoundFolder>> {
    let until = Instant::now() + LOOK_FOR;
    let mut found = Vec::new();
    let mut left = MOST_FOLDERS;
    let mut level = vec![String::new()];
    for depth in 0..=DEEPEST {
        level.truncate(left);
        left -= level.len();
        let looks = level
            .into_iter()
            .map(|folder| async move { look_in(files, &folder).await });
        let mut looks = stream::iter(looks.collect::<Vec<_>>()).buffered(FOLDERS_AT_ONCE);
        let mut next = Vec::new();
        while let Ok(Some(result)) = timeout_at(until, looks.next()).await {
            let (site, below) = result?;
            found.extend(site);
            next.extend(below);
        }
        if depth == DEEPEST || next.is_empty() || Instant::now() >= until {
            break;
        }
        level = next;
    }
    // Two links can lead to the same folder.
    let mut seen = BTreeSet::new();
    found.retain(|site| seen.insert(site.folder.clone()));
    Ok(found)
}

async fn look_in(files: &Files, folder: &str) -> Result<(Option<FoundFolder>, Vec<String>)> {
    let entries = match files.list(folder).await {
        Ok((entries, _)) => entries,
        // Most accounts can see folders that they may not open.
        Err(error) if is_about_one_folder(&error) => return Ok((None, Vec::new())),
        Err(error) => return Err(error),
    };
    let has = |name: &str| entries.iter().any(|entry| entry.name == name);
    let site = if has("wp-includes") && (has("wp-load.php") || has("wp-config.php")) {
        let file = join(folder, VERSION_FILE);
        let version = match files.read_start(&file, START_OF_VERSION_FILE).await {
            Ok(file) => wordpress_version(file.expose()),
            Err(error) if is_about_one_folder(&error) => None,
            Err(error) => return Err(error),
        };
        files.real_folder(folder).await?.map(|folder| FoundFolder {
            folder,
            wordpress_version: version,
        })
    } else {
        None
    };
    let below = entries
        .iter()
        .filter(|entry| may_hold_a_site(entry))
        .map(|entry| join(folder, &entry.name))
        .collect();
    Ok((site, below))
}

fn may_hold_a_site(entry: &FileEntry) -> bool {
    let is_folder = entry.kind == FileKind::Folder
        || entry
            .link
            .as_ref()
            .is_some_and(|link| link.leads == LinkLeads::ToFolder);
    is_folder
        && entry.is_exact_name
        && !entry.name.starts_with('.')
        && !SKIPPED.contains(&entry.name.as_str())
}

fn is_about_one_folder(error: &WpKeepError) -> bool {
    matches!(
        error.code,
        ErrorCode::PermissionDenied
            | ErrorCode::FilesystemError
            | ErrorCode::PathOutsideRoot
            | ErrorCode::InvalidInput
    )
}

fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

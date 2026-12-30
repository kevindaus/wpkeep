use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use async_trait::async_trait;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use time::OffsetDateTime;
use wpkeep_core::{
    connections::HostKeys,
    contracts::{
        Adapter, AdapterKind, AdapterSession, Authentication, CapabilityId, CapabilityReport,
        CapabilityState, ConnectionProfile, Effect, ErrorCode, IdentityStrength,
        InstallationIdentity, Operation, OperationId, Result, RunContext, Validate, WpKeepError,
    },
    operations::{FilePath, FilesInfo, FilesInfoOutput, FilesList, FilesListOutput},
};
use wpkeep_ssh::SshConnection;

use crate::{
    SftpSettings,
    config_file::database_hash,
    files::{Files, start},
};

const NOT_POSSIBLE: &str = "WPKeep can't do this over SFTP.";
const SETTINGS_FILE: &str = "wp-config.php";
const LARGEST_SETTINGS_FILE: usize = 256 * 1024;

/// Works with the files of a site over SFTP.
pub struct SftpAdapter {
    host_keys: Arc<HostKeys>,
    handles: BTreeSet<OperationId>,
}

impl SftpAdapter {
    #[must_use]
    pub fn new(host_keys: Arc<HostKeys>) -> Self {
        Self {
            host_keys,
            handles: BTreeSet::from([FilesList::ID, FilesInfo::ID]),
        }
    }
}

#[async_trait]
impl Adapter for SftpAdapter {
    fn kind(&self) -> AdapterKind {
        AdapterKind::SFTP
    }

    fn handles(&self) -> &BTreeSet<OperationId> {
        &self.handles
    }

    fn check_settings(&self, settings: &BTreeMap<String, String>) -> Result<()> {
        SftpSettings::read(settings).map(|_| ())
    }

    async fn open(
        &self,
        profile: &ConnectionProfile,
        authentication: Arc<dyn Authentication>,
        context: &RunContext,
    ) -> Result<Box<dyn AdapterSession>> {
        let settings = SftpSettings::read(&profile.settings)?;
        let connection =
            SshConnection::open(profile, authentication.as_ref(), &self.host_keys, context).await?;
        context
            .limit(Effect::None, async {
                context.step("Starting SFTP. No command runs on the server.");
                let session = start(&connection).await?;
                // Asked for only now, because looking for the folder needs a
                // server that is trusted and a login that works.
                let Some(folder) = &settings.site_folder else {
                    return Err(WpKeepError::harmless(
                        ErrorCode::InvalidInput,
                        "The login works. Choose the site's folder to finish.",
                    ));
                };
                context.step(format!("Opening {folder}."));
                let files = Files::below(session, folder).await.map_err(as_a_setting)?;
                Ok::<Box<dyn AdapterSession>, _>(Box::new(SftpSession {
                    connection,
                    files,
                    handles: self.handles.clone(),
                }))
            })
            .await
    }
}

/// Opening may only fail because of the connection or its settings.
fn as_a_setting(mut error: WpKeepError) -> WpKeepError {
    if matches!(
        error.code,
        ErrorCode::FilesystemError | ErrorCode::PermissionDenied
    ) {
        error.code = ErrorCode::InvalidInput;
        "This account can't open the site's folder. Check the folder in the connection."
            .clone_into(&mut error.message);
    }
    error
}

struct SftpSession {
    connection: SshConnection,
    files: Files,
    handles: BTreeSet<OperationId>,
}

#[async_trait]
impl AdapterSession for SftpSession {
    /// Files alone don't say which address a site has. What they can show is
    /// that WordPress is there, and which database it uses.
    async fn identify(&self, context: &RunContext) -> Result<InstallationIdentity> {
        let read = async {
            context.step("Looking for WordPress in the folder.");
            let settings = self.files.read_start(SETTINGS_FILE, LARGEST_SETTINGS_FILE);
            let database_hash = match settings.await {
                Ok(file) if file.expose().len() < LARGEST_SETTINGS_FILE => {
                    database_hash(file.expose())
                }
                // Its place or its rights can be unusual.
                Ok(_) => None,
                Err(error) if is_about_a_file(&error) => {
                    let core = self.files.info("wp-includes/version.php").await;
                    match core {
                        Ok(Some(_)) => None,
                        Err(error) if !is_about_a_file(&error) => return Err(error),
                        _ => return Err(no_wordpress()),
                    }
                }
                Err(error) => return Err(error),
            };
            Ok(InstallationIdentity {
                home_url: String::new(),
                database_hash,
                agent_id: None,
                strength: IdentityStrength::PathOnly,
            })
        };
        context.limit(Effect::None, read).await
    }

    async fn probe(
        &self,
        operations: &[OperationId],
        context: &RunContext,
    ) -> Result<Vec<CapabilityReport>> {
        // Reading any folder needs the same as reading the site's own.
        let looked = context
            .limit(Effect::None, self.files.list(""))
            .await
            .map(|_| ());
        let (state, reason) = match looked {
            Ok(()) => (CapabilityState::Supported, None),
            Err(error) if error.code == ErrorCode::PermissionDenied => {
                (CapabilityState::Denied, Some(error.message))
            }
            Err(error) if error.code == ErrorCode::Unsupported => {
                (CapabilityState::Unsupported, Some(error.message))
            }
            Err(error) if is_about_a_file(&error) => {
                (CapabilityState::Unavailable, Some(error.message))
            }
            Err(error) => return Err(error),
        };
        operations
            .iter()
            .map(|operation| {
                let (state, reason) = if self.handles.contains(operation) {
                    (state, reason.clone())
                } else {
                    (CapabilityState::Unsupported, Some(NOT_POSSIBLE.to_owned()))
                };
                Ok(CapabilityReport {
                    capability: CapabilityId::try_from(operation.as_str().to_owned())
                        .map_err(|_| not_valid())?,
                    adapter: AdapterKind::SFTP,
                    state,
                    reason,
                    checked_at: OffsetDateTime::now_utc(),
                })
            })
            .collect()
    }

    async fn run(
        &self,
        operation: &OperationId,
        input: Value,
        context: &RunContext,
    ) -> Result<Value> {
        let run = async {
            if *operation == FilesList::ID {
                let (entries, has_more) = self.files.list(&path(input)?).await?;
                answer(FilesListOutput { entries, has_more })
            } else if *operation == FilesInfo::ID {
                let entry = self.files.info(&path(input)?).await?;
                answer(FilesInfoOutput { entry })
            } else {
                Err(WpKeepError::harmless(ErrorCode::Unsupported, NOT_POSSIBLE))
            }
        };
        context.limit(Effect::None, run).await
    }

    async fn close(&self) {
        self.connection.close().await;
    }
}

fn is_about_a_file(error: &WpKeepError) -> bool {
    matches!(
        error.code,
        ErrorCode::FilesystemError
            | ErrorCode::PermissionDenied
            | ErrorCode::PathOutsideRoot
            | ErrorCode::InvalidInput
    )
}

fn no_wordpress() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::InvalidInput,
        "There is no WordPress site in this folder.",
    )
}

fn not_valid() -> WpKeepError {
    WpKeepError::harmless(ErrorCode::InvalidInput, "This request isn't valid.")
}

/// Checked here again, because everything depends on it.
fn path(input: Value) -> Result<String> {
    let wanted: FilePath = question(input)?;
    wanted.validate().map_err(|_| not_valid())?;
    Ok(wanted.path)
}

fn question<T: DeserializeOwned>(input: Value) -> Result<T> {
    serde_json::from_value(input).map_err(|_| not_valid())
}

fn answer(output: impl Serialize) -> Result<Value> {
    serde_json::to_value(output).map_err(|_| {
        WpKeepError::harmless(
            ErrorCode::InvalidResponse,
            "The server sent an answer WPKeep doesn't understand.",
        )
    })
}

//! Fails when the TypeScript types no longer match the Rust ones.
//! Run with `WPKEEP_UPDATE_TYPES=1` to write the current versions.

#![allow(clippy::unwrap_used)]

use std::{fs, path::Path};

use ts_rs::{Config, TS};
use wpkeep::views::{
    AgentRemovedView, AgentSiteView, AgentView, AppInfo, BackupProgress, BackupSettingsView,
    BackupStage, BackupView, ChosenFileView, ClaudeAskedView, ClaudeRequestView, ClaudeView,
    CronSettingsView, CronState, CronView, ErrorView, FindingView, FoundFolderView, HealthView,
    HostKeyView, LogLineView, OldFilesView, OtherSiteView, ProfileView, RecoveryCodeView,
    RestoreStage, RestoreView, RunView, SiteBackupView, SiteForm, SiteUpdatesView, SiteView,
    SoftwareView, TransferView, UpdateItem, UpdateRunStage, UpdateRunView, UpdateSettingsView,
    UpdateState, UpdateView, UpdatedBy, UptimeState, UptimeView, VaultView,
};
use wpkeep_core::{
    contracts::{
        ConnectionStatus, CredentialKind, Environment, ErrorCode, FileChange, ProfileState,
        UserAction,
    },
    health::{Check, Finding, Level},
    operations::{
        BackupSchedule, BackupScope, BackupSettings, CronSettings, CronStatusOutput, CronTask,
        FileEntry, FileKind, FileLink, FileSaved, FileText, FilesDeleteInput, FilesDeleteOutput,
        FilesInfoOutput, FilesListOutput, FilesMoveInput, FilesPutBackInput, FilesPutBackOutput,
        FilesUploadInput, FilesWriteInput, LeftOut, LinkLeads, PhpSource, Plugin,
        PluginsActivateInput, PluginsDeactivateInput, PluginsListOutput, PluginsSwitchOutput,
        SiteCheckOutput, SystemInfoOutput, Theme, ThemeState, ThemesActivateInput,
        ThemesListOutput, UpdateInput, UpdateKind, UpdateSettings, WordpressReleases,
        WordpressUpdateInput,
    },
};

fn check<T: TS + 'static>() {
    let config = Config::default();
    let expected = T::export_to_string(&config).unwrap();
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../ui/src/generated")
        .join(T::output_path().unwrap());

    if std::env::var_os("WPKEEP_UPDATE_TYPES").is_some() {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, &expected).unwrap();
    }

    let actual = fs::read_to_string(&path)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    assert_eq!(
        actual,
        expected,
        "{} is out of date. Run WPKEEP_UPDATE_TYPES=1 cargo test -p wpkeep",
        path.display()
    );
}

#[test]
fn generated_types_are_current() {
    check::<AgentRemovedView>();
    check::<AgentSiteView>();
    check::<AgentView>();
    check::<AppInfo>();
    check::<BackupProgress>();
    check::<BackupSchedule>();
    check::<BackupScope>();
    check::<BackupSettings>();
    check::<BackupSettingsView>();
    check::<ClaudeAskedView>();
    check::<ClaudeRequestView>();
    check::<ClaudeView>();
    check::<wpkeep::claude::RequestState>();
    check::<BackupStage>();
    check::<BackupView>();
    check::<RecoveryCodeView>();
    check::<RestoreStage>();
    check::<RestoreView>();
    check::<ChosenFileView>();
    check::<TransferView>();
    check::<OldFilesView>();
    check::<FilesPutBackInput>();
    check::<FilesPutBackOutput>();
    check::<ErrorView>();
    check::<FoundFolderView>();
    check::<FileEntry>();
    check::<FileKind>();
    check::<FileLink>();
    check::<FileText>();
    check::<FileChange>();
    check::<FileSaved>();
    check::<FilesDeleteInput>();
    check::<FilesDeleteOutput>();
    check::<FilesMoveInput>();
    check::<FilesUploadInput>();
    check::<FilesWriteInput>();
    check::<FilesInfoOutput>();
    check::<FilesListOutput>();
    check::<LinkLeads>();
    check::<HostKeyView>();
    check::<LogLineView>();
    check::<OtherSiteView>();
    check::<ProfileView>();
    check::<RunView>();
    check::<SiteBackupView>();
    check::<SiteForm>();
    check::<SiteView>();
    check::<SoftwareView>();
    check::<UpdateView>();
    check::<UpdateItem>();
    check::<UpdateKind>();
    check::<UpdateState>();
    check::<UpdateRunStage>();
    check::<UpdateRunView>();
    check::<UpdatedBy>();
    check::<UpdateSettings>();
    check::<UpdateSettingsView>();
    check::<SiteUpdatesView>();
    check::<LeftOut>();
    check::<WordpressReleases>();
    check::<UptimeState>();
    check::<CronState>();
    check::<CronView>();
    check::<CronSettings>();
    check::<CronSettingsView>();
    check::<CronStatusOutput>();
    check::<CronTask>();
    check::<UptimeView>();
    check::<HealthView>();
    check::<FindingView>();
    check::<Finding>();
    check::<Check>();
    check::<Level>();
    check::<VaultView>();
    check::<ConnectionStatus>();
    check::<CredentialKind>();
    check::<Environment>();
    check::<ErrorCode>();
    check::<ProfileState>();
    check::<UserAction>();
    check::<Plugin>();
    check::<PluginsListOutput>();
    check::<PhpSource>();
    check::<SystemInfoOutput>();
    check::<Theme>();
    check::<ThemeState>();
    check::<ThemesListOutput>();
    check::<PluginsActivateInput>();
    check::<PluginsDeactivateInput>();
    check::<PluginsSwitchOutput>();
    check::<SiteCheckOutput>();
    check::<ThemesActivateInput>();
    check::<UpdateInput>();
    check::<WordpressUpdateInput>();
}

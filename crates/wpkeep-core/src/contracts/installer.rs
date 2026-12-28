use std::collections::BTreeMap;

use async_trait::async_trait;

use super::{AgentId, Result, Site};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallMethod {
    Ssh,
    Sftp,
    Manual,
}

/// The agent's files for one site, by path relative to the agent's folder.
#[derive(Clone, Debug)]
pub struct AgentBundle {
    pub agent_id: AgentId,
    pub folder: String,
    pub files: BTreeMap<String, Vec<u8>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallReceipt {
    pub agent_id: AgentId,
    pub folder: String,
}

/// What an independent look at the agent's files found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verification {
    /// SHA-256 of each file, by relative path.
    Hashes(BTreeMap<String, String>),
    /// WPKeep cannot see the files. An agent's report about itself is no proof.
    NotPossible,
}

/// Puts the agent on a site. First implemented in Phase 4.
#[async_trait]
pub trait AgentInstaller: Send + Sync {
    fn method(&self) -> InstallMethod;
    async fn install(&self, site: &Site, bundle: &AgentBundle) -> Result<InstallReceipt>;
    async fn verify(&self, receipt: &InstallReceipt) -> Result<Verification>;
    async fn uninstall(&self, receipt: &InstallReceipt) -> Result<()>;
}

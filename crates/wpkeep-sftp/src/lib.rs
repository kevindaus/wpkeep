//! Works with a site's files over SFTP, inside the site's own folder only. No
//! command ever runs on the server.

mod adapter;
mod agent;
mod changes;
mod config_file;
mod deletion;
mod errors;
mod files;
mod finder;
mod settings;

pub use adapter::SftpAdapter;
pub use finder::{FoundFolder, find_sites};
pub use settings::SftpSettings;

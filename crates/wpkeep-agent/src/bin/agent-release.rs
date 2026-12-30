//! Signs the agent's code. See `docs/agent-releases.md`. It is never part of
//! the app, and the private key never passes through it: OpenSSH's own
//! `ssh-keygen` signs, and asks for the passphrase.

#![allow(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "this is a command line tool"
)]

use std::{
    env,
    error::Error,
    fs,
    path::Path,
    process::{Command, ExitCode},
};

use serde_json::Value;
use time::{Duration, OffsetDateTime};
use wpkeep_agent::{AgentRelease, RELEASE_PURPOSE, release_list};

/// An older copy of WPKeep can give a site this version for that long.
const VALID: Duration = Duration::days(365);
const FOLDER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../agent/release");

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let arguments: Vec<String> = env::args().skip(1).collect();
    match arguments
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["sign", key] => sign(key),
        ["check"] => check(),
        _ => Err("Use: agent-release sign <private key file>, or: agent-release check".into()),
    }
}

fn sign(key: &str) -> Result<(), Box<dyn Error>> {
    let list = Path::new(FOLDER).join("list.json");
    let signature = Path::new(FOLDER).join("list.json.sig");
    let new = release_list((OffsetDateTime::now_utc() + VALID).date())?;
    let (before, after) = (about(&fs::read_to_string(&list)?), about(&new));
    if before.0 == after.0 && before.1 != after.1 {
        return Err("The code changed since this version was signed. Raise the version in agent/src/start.php, because agents only accept a newer one.".into());
    }
    fs::write(&list, new)?;
    // ssh-keygen asks before it replaces a file.
    fs::write(&signature, "")?;
    fs::remove_file(&signature)?;
    let done = Command::new("ssh-keygen")
        .args(["-Y", "sign", "-n", RELEASE_PURPOSE, "-f", key])
        .arg(&list)
        .status()?;
    if !done.success() {
        fs::write(&signature, "")?;
        return Err("ssh-keygen didn't sign the release.".into());
    }
    println!("Signed. Now run: cargo run -p wpkeep-agent --bin agent-release -- check");
    Ok(())
}

/// The version and the files.
fn about(list: &str) -> (Value, Value) {
    let list: Value = serde_json::from_str(list).unwrap_or_default();
    (list["version"].clone(), list["files"].clone())
}

fn check() -> Result<(), Box<dyn Error>> {
    let release = AgentRelease::shipped()?;
    if !release.is_current((OffsetDateTime::now_utc() + Duration::days(30)).date()) {
        return Err("The signed agent expires within a month. Sign it again.".into());
    }
    println!("Version {} of the agent is signed.", release.version());
    Ok(())
}

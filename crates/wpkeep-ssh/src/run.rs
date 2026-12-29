//! Runs one command on an open connection.

use russh::{Channel, ChannelMsg, ChannelOpenFailure, ChannelWriteHalf, Error, client::Msg};
use wpkeep_core::contracts::{Effect, ErrorCode, Result, RunContext, UserAction, WpKeepError};

use crate::{
    SshConnection,
    command::{Command, Owner, quote},
    errors::connection_error,
};

const MOST_OUTPUT: usize = 4 * 1024 * 1024;
const MOST_ERROR_TEXT: usize = 64 * 1024;

/// Contains what a careless shell would change.
pub(crate) const QUOTING_CHECK: &str = r#"wpkeep:'"\ $HOME `id` !! *:"#;

/// What a command printed. The site is not trusted, so neither is this, and
/// it must not be logged or shown.
pub struct Output {
    /// Missing when a signal ended the command.
    pub exit_code: Option<u32>,
    pub stdout: Vec<u8>,
    /// Only the beginning, if it is very long.
    pub stderr: Vec<u8>,
}

/// What WPKeep knows about the account that logged in.
#[derive(Clone, Copy, Debug)]
pub struct Account {
    pub is_root: bool,
}

impl SshConnection {
    /// Runs a command that only reads. If the user cancels or time runs out,
    /// the command is told to stop.
    pub async fn run(&self, command: &Command, context: &RunContext) -> Result<Output> {
        context
            .limit(Effect::None, async {
                let account = self.account().await?;
                if account.is_root && command.is_unsafe_for_root() {
                    return Err(WpKeepError::harmless(
                        ErrorCode::PermissionDenied,
                        "WPKeep doesn't run a site's code as root.",
                    ));
                }
                self.execute(&command.line()).await
            })
            .await
    }

    /// Finds the account that a site's files belong to. For a normal login,
    /// there is nothing to switch to.
    pub async fn owner_to_use(&self, folder: &str, context: &RunContext) -> Result<Option<Owner>> {
        let account = context.limit(Effect::None, self.account()).await?;
        if !account.is_root {
            return Ok(None);
        }
        let folder = folder.trim_end_matches('/');
        let command = Command::tool("stat")
            .option("--format=owner:%U:")
            .option("--")
            .value("", &format!("{folder}/"))?
            // A link counts as itself. Otherwise the owner of one site could
            // point at another account's file and run code as that account.
            .value("", &format!("{folder}/wp-load.php"))?;
        let output = self.run(&command, context).await?;
        if output.exit_code != Some(0) {
            return Err(WpKeepError::harmless(
                ErrorCode::InvalidInput,
                "There is no WordPress site in this folder.",
            ));
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let owners: Vec<_> = text
            .lines()
            .filter_map(|line| line.strip_prefix("owner:")?.strip_suffix(':'))
            .collect();
        let [folder_owner, file_owner] = owners[..] else {
            return Err(no_owner());
        };
        if folder_owner != file_owner && folder_owner != "root" {
            return Err(no_owner());
        }
        Owner::new(file_owner).map(Some).ok_or_else(no_owner)
    }

    /// Checks once per connection that commands work, that the shell respects
    /// quotes, and who is logged in.
    async fn account(&self) -> Result<Account> {
        self.account
            .get_or_try_init(|| async {
                let check = quote(QUOTING_CHECK);
                let output = self
                    .execute(&format!("printf '%s' {check} && id -u"))
                    .await?;
                // Login files can print before and after.
                let text = String::from_utf8_lossy(&output.stdout);
                let user = text
                    .split_once(QUOTING_CHECK)
                    .and_then(|(_, rest)| rest.lines().next()?.trim().parse::<u32>().ok());
                user.map(|id| Account { is_root: id == 0 }).ok_or_else(|| {
                    tracing::info!(exit_code = ?output.exit_code, "the shell failed the check");
                    no_commands()
                })
            })
            .await
            .copied()
    }

    async fn execute(&self, line: &str) -> Result<Output> {
        // Servers allow about ten at once, and other programs of the same
        // user may need some.
        let _turn = self
            .turns
            .acquire()
            .await
            .map_err(|_| connection_error(&Error::Disconnect))?;
        let channel = self
            .handle
            .channel_open_session()
            .await
            .map_err(|error| match error {
                Error::ChannelOpenFailure(ChannelOpenFailure::AdministrativelyProhibited) => {
                    no_commands()
                }
                other => connection_error(&other),
            })?;
        Running::start(channel, line).await?.finish().await
    }
}

fn no_commands() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::Unsupported,
        "This account can't run commands on the server. It may be for file transfer only.",
    )
}

fn no_owner() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::PermissionDenied,
        "WPKeep can't tell which account this site belongs to. Log in with the site's own account instead of root.",
    )
    .with_action(UserAction::UpdateCredentials)
}

/// A command on its channel. Dropping it early stops the command.
struct Running {
    reading: russh::ChannelReadHalf,
    stop: StopOnDrop,
}

struct StopOnDrop(Option<ChannelWriteHalf<Msg>>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        if let (Some(channel), Ok(runtime)) = (self.0.take(), tokio::runtime::Handle::try_current())
        {
            runtime.spawn(async move {
                // The end of the input is what stops the command. See `WATCH`.
                let _ = channel.eof().await;
                let _ = channel.close().await;
            });
        }
    }
}

impl Running {
    async fn start(channel: Channel<Msg>, line: &str) -> Result<Self> {
        let (reading, writing) = channel.split();
        let stop = StopOnDrop(Some(writing));
        if let Some(channel) = &stop.0 {
            channel
                .exec(true, line)
                .await
                .map_err(|error| connection_error(&error))?;
        }
        Ok(Self { reading, stop })
    }

    async fn finish(mut self) -> Result<Output> {
        let mut output = Output {
            exit_code: None,
            stdout: Vec::new(),
            stderr: Vec::new(),
        };
        let mut ended = false;
        while let Some(message) = self.reading.wait().await {
            match message {
                ChannelMsg::Data { data } => {
                    if output.stdout.len() + data.len() > MOST_OUTPUT {
                        return Err(WpKeepError::harmless(
                            ErrorCode::InvalidResponse,
                            "The site sent far more than WPKeep expected.",
                        ));
                    }
                    output.stdout.extend_from_slice(&data);
                }
                ChannelMsg::ExtendedData { data, .. } => {
                    let room = MOST_ERROR_TEXT - output.stderr.len();
                    output.stderr.extend(data.iter().take(room));
                }
                ChannelMsg::Failure => return Err(no_commands()),
                ChannelMsg::ExitStatus { exit_status } => {
                    ended = true;
                    output.exit_code = Some(exit_status);
                }
                ChannelMsg::ExitSignal { .. } => ended = true,
                _ => {}
            }
        }
        if !ended {
            // The connection broke, or the server never said how it went.
            return Err(connection_error(&Error::Disconnect));
        }
        self.stop.0 = None;
        Ok(output)
    }
}

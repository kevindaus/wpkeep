//! Runs one command on an open connection.

use std::time::Duration;

use bytes::Bytes;
use russh::{Channel, ChannelMsg, ChannelOpenFailure, ChannelWriteHalf, Error, client::Msg};
use tokio::sync::SemaphorePermit;
use wpkeep_core::contracts::{
    BackupSource, Effect, ErrorCode, Result, RunContext, RunId, UserAction, WpKeepError,
};

use crate::{
    SshConnection,
    command::{Command, Owner, quote},
    errors::connection_error,
    wordpress::{NO_WORDPRESS, NOT_ALLOWED},
};

const MOST_OUTPUT: usize = 4 * 1024 * 1024;
const MOST_ERROR_TEXT: usize = 64 * 1024;
/// How much a login may print before a command starts.
const MOST_GREETING: usize = 64 * 1024;
/// How long a stream may pause before WPKeep gives up on it.
const LONGEST_SILENCE: Duration = Duration::from_secs(300);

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
    /// Runs a command and treats it as one that only reads. If the user cancels
    /// or time runs out, it is told to stop. The commands that change
    /// something are in `setup.rs` and `changes.rs`, which report that
    /// themselves.
    pub async fn run(&self, command: &Command, context: &RunContext) -> Result<Output> {
        context
            .limit(Effect::None, async {
                let account = self.account().await?;
                if account.is_root && command.is_unsafe_for_root() {
                    return Err(site_code_as_root());
                }
                self.execute(&command.line(), Input::Open).await
            })
            .await
    }

    /// Checks that the folder holds a WordPress site. Returns the account to
    /// use for it, or nothing if the account that logged in will do.
    pub async fn owner_to_use(&self, folder: &str, context: &RunContext) -> Result<Option<Owner>> {
        let account = context.limit(Effect::None, self.account()).await?;
        let file = format!("{folder}/wp-load.php");
        // English messages, so that the reason for a failure can be told.
        let english = Command::tool("env").option("LC_ALL=C");
        let command = if account.is_root {
            english
                .option("stat")
                .option("--format=owner:%U:")
                .option("--")
                .value("", &format!("{folder}/"))?
                // A link counts as itself. Otherwise the owner of one site
                // could point at another account's file and run code as that
                // account.
                .value("", &file)?
        } else {
            english.option("ls").option("--").value("", &file)?
        };
        let output = self.run(&command, context).await?;
        if output.exit_code != Some(0) {
            let hidden = String::from_utf8_lossy(&output.stderr).contains("Permission denied");
            let (code, message) = if hidden {
                (ErrorCode::PermissionDenied, NOT_ALLOWED)
            } else {
                (ErrorCode::InvalidInput, NO_WORDPRESS)
            };
            return Err(WpKeepError::harmless(code, message));
        }
        if !account.is_root {
            return Ok(None);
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
                    // A file transfer server would wait for input forever.
                    .execute(&format!("printf '%s' {check} && id -u"), Input::Ended)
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

    /// Starts a command whose output is too long to keep in memory. Read it
    /// with [`Stream::next`] and check how it ended with [`Stream::finish`].
    /// The caller sets the limits.
    pub async fn stream(&self, command: &Command) -> Result<Stream<'_>> {
        let account = self.account().await?;
        if account.is_root && command.is_unsafe_for_root() {
            return Err(site_code_as_root());
        }
        // Login files can print first, and that must not end up in the output.
        let marker = format!("wpkeep:{}:", RunId::random());
        let (turn, channel) = self.open_channel().await?;
        let mut stream = Stream {
            running: Running::start(channel, &command.marked_line(&marker), Input::Open).await?,
            first: Vec::new(),
            _turn: turn,
        };
        let mut seen = Vec::new();
        while let Some(data) = stream.running.next().await? {
            seen.extend_from_slice(&data);
            if let Some(at) = find(&seen, marker.as_bytes()) {
                stream.first = seen.split_off(at + marker.len());
                return Ok(stream);
            }
            if seen.len() > MOST_GREETING {
                break;
            }
        }
        Err(too_much())
    }

    /// Runs a command that takes `source` as its input, up to the end of the
    /// current part. `sent` hears about every piece. The caller sets the
    /// limits. Dropping this early ends the input.
    pub async fn send(
        &self,
        command: &Command,
        source: &dyn BackupSource,
        mut sent: impl FnMut(usize) + Send,
    ) -> Result<Output> {
        let account = self.account().await?;
        if account.is_root && command.is_unsafe_for_root() {
            return Err(site_code_as_root());
        }
        let (_turn, channel) = self.open_channel().await?;
        let mut running = Running::start(channel, &command.line(), Input::Open).await?;
        while !running.outcome.ended
            && let Some(data) = source.read().await?
        {
            let size = data.len();
            running.write(data).await?;
            sent(size);
        }
        // What it prints is for nobody.
        running.end_input().await;
        while running.next().await?.is_some() {}
        running.finish(Vec::new())
    }

    async fn execute(&self, line: &str, input: Input) -> Result<Output> {
        let (_turn, channel) = self.open_channel().await?;
        let mut running = Running::start(channel, line, input).await?;
        let mut stdout = Vec::new();
        while let Some(data) = running.next().await? {
            if stdout.len() + data.len() > MOST_OUTPUT {
                return Err(too_much());
            }
            stdout.extend_from_slice(&data);
        }
        running.finish(stdout)
    }

    async fn open_channel(&self) -> Result<(SemaphorePermit<'_>, Channel<Msg>)> {
        // Servers allow about ten at once, and other programs of the same
        // user may need some.
        let turn = self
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
        Ok((turn, channel))
    }
}

/// The output of a command while it runs. Dropping it early stops the command.
pub struct Stream<'a> {
    running: Running,
    /// What came together with the marker.
    first: Vec<u8>,
    _turn: SemaphorePermit<'a>,
}

impl Stream<'_> {
    /// Nothing at the end. Fails when nothing arrives for a long time.
    pub async fn next(&mut self) -> Result<Option<Vec<u8>>> {
        if !self.first.is_empty() {
            return Ok(Some(std::mem::take(&mut self.first)));
        }
        tokio::time::timeout(LONGEST_SILENCE, self.running.next())
            .await
            .map(|next| Ok(next?.map(Vec::from)))
            .unwrap_or_else(|_| {
                Err(WpKeepError::harmless(
                    ErrorCode::OperationTimedOut,
                    "The site stopped sending data.",
                ))
            })
    }

    /// The normal output is empty here, because the caller has it.
    pub fn finish(self) -> Result<Output> {
        self.running.finish(Vec::new())
    }
}

/// Where `part` begins in `text`.
pub fn find(text: &[u8], part: &[u8]) -> Option<usize> {
    text.windows(part.len()).position(|window| window == part)
}

fn too_much() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::InvalidResponse,
        "The site sent far more than WPKeep expected.",
    )
}

fn site_code_as_root() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::PermissionDenied,
        "WPKeep doesn't run a site's code as root.",
    )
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

/// Commands stop when their input ends, so it normally stays open.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Input {
    Open,
    Ended,
}

/// A command on its channel. Dropping it early stops the command.
struct Running {
    reading: russh::ChannelReadHalf,
    stop: StopOnDrop,
    outcome: Outcome,
}

#[derive(Default)]
struct Outcome {
    /// Whether the server said how the command ended.
    ended: bool,
    exit_code: Option<u32>,
    stderr: Vec<u8>,
}

impl Outcome {
    /// Answers normal output and keeps the rest.
    fn note(&mut self, message: ChannelMsg) -> Result<Option<Bytes>> {
        match message {
            ChannelMsg::Data { data } => return Ok(Some(data)),
            ChannelMsg::ExtendedData { data, .. } => {
                let room = MOST_ERROR_TEXT - self.stderr.len();
                self.stderr.extend(data.iter().take(room));
            }
            ChannelMsg::Failure => return Err(no_commands()),
            ChannelMsg::ExitStatus { exit_status } => {
                self.ended = true;
                self.exit_code = Some(exit_status);
            }
            ChannelMsg::ExitSignal { .. } => self.ended = true,
            _ => {}
        }
        Ok(None)
    }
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
    async fn start(channel: Channel<Msg>, line: &str, input: Input) -> Result<Self> {
        let (reading, writing) = channel.split();
        let stop = StopOnDrop(Some(writing));
        if let Some(channel) = &stop.0 {
            channel
                .exec(true, line)
                .await
                .map_err(|error| connection_error(&error))?;
            if input == Input::Ended {
                let _ = channel.eof().await;
            }
        }
        Ok(Self {
            reading,
            stop,
            outcome: Outcome::default(),
        })
    }

    /// Sends all of `data`, unless the command ends before it took everything.
    async fn write(&mut self, data: Vec<u8>) -> Result<()> {
        let Self {
            reading,
            stop,
            outcome,
        } = self;
        let Some(channel) = &stop.0 else {
            return Ok(());
        };
        let work = async {
            let sending = channel.data_bytes(data);
            tokio::pin!(sending);
            loop {
                tokio::select! {
                    result = &mut sending => {
                        return result.map_err(|error| connection_error(&error));
                    }
                    message = reading.wait() => match message {
                        Some(message) => {
                            outcome.note(message)?;
                            if outcome.ended {
                                return Ok(());
                            }
                        }
                        None => return Err(connection_error(&Error::Disconnect)),
                    },
                }
            }
        };
        tokio::time::timeout(LONGEST_SILENCE, work)
            .await
            .unwrap_or_else(|_| {
                Err(WpKeepError::harmless(
                    ErrorCode::OperationTimedOut,
                    "The site stopped taking data.",
                ))
            })
    }

    async fn end_input(&self) {
        if let Some(channel) = &self.stop.0 {
            let _ = channel.eof().await;
        }
    }

    /// The next piece of normal output, or nothing once the command ended.
    async fn next(&mut self) -> Result<Option<Bytes>> {
        while let Some(message) = self.reading.wait().await {
            if let Some(data) = self.outcome.note(message)? {
                return Ok(Some(data));
            }
        }
        Ok(None)
    }

    fn finish(mut self, stdout: Vec<u8>) -> Result<Output> {
        if !self.outcome.ended {
            // The connection broke, or the server never said how it went.
            return Err(connection_error(&Error::Disconnect));
        }
        self.stop.0 = None;
        Ok(Output {
            exit_code: self.outcome.exit_code,
            stdout,
            stderr: self.outcome.stderr,
        })
    }
}

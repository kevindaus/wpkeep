use std::{borrow::Cow, net::Shutdown, sync::Arc, time::Duration};

use russh::{
    AlgorithmKind, ChannelMsg, Disconnect, Error,
    client::{self, Handle},
    keys::Algorithm,
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::{TcpStream, lookup_host},
    sync::{OnceCell, Semaphore},
};
use wpkeep_core::{
    connections::HostKeys,
    contracts::{
        Authentication, ConnectionProfile, Effect, ErrorCode, Purpose, Result, RunContext,
        UserAction, WpKeepError,
    },
};

use crate::{
    Destination,
    errors::{Stop, connection_error},
    host_key::{Gate, algorithms},
    login::Login,
    run::Account,
};

/// Notices within two minutes that a quiet connection has died.
const KEEP_ALIVE: Duration = Duration::from_secs(30);
const MISSED_ANSWERS: usize = 3;
const COMMANDS_AT_ONCE: usize = 4;

/// A connection to a server that is recognized and has accepted the login.
pub struct SshConnection {
    pub(crate) handle: Handle<Gate>,
    pub(crate) turns: Semaphore,
    pub(crate) account: OnceCell<Account>,
    _socket: Socket,
}

/// Ends the network connection when dropped. The library runs each connection
/// in the background, and on its own it would keep waiting for a server that
/// went silent after WPKeep gave up.
struct Socket(std::net::TcpStream);

impl Drop for Socket {
    fn drop(&mut self) {
        let _ = self.0.shutdown(Shutdown::Both);
    }
}

/// A server that has shown the right key, before login.
struct Connected {
    handle: Handle<Gate>,
    socket: Socket,
}

impl SshConnection {
    /// Connects, checks the server's key, and only then logs in.
    pub async fn open(
        profile: &ConnectionProfile,
        authentication: &dyn Authentication,
        host_keys: &Arc<HostKeys>,
        context: &RunContext,
    ) -> Result<Self> {
        context
            .limit(Effect::None, async {
                let to = Destination::read(&profile.settings)?;
                context.step("Reading the saved login.");
                // Read first. A locked vault must not cost a connection.
                let login = login(profile, authentication).await?;
                Self::log_in(&to, login, host_keys, context).await
            })
            .await
    }

    /// Connects with a login that was already read. The caller sets the limits.
    pub(crate) async fn log_in(
        to: &Destination,
        login: Login,
        host_keys: &Arc<HostKeys>,
        context: &RunContext,
    ) -> Result<Self> {
        context.step(format!("Connecting to {}.", to.server));
        let mut server = connect(to, host_keys).await?;
        context.step(format!(
            "The server showed the key you accepted. Logging in as {} with {}.",
            to.user,
            login.name()
        ));
        login.perform(&mut server.handle, &to.user).await?;
        context.step("Logged in.");
        Ok(Self {
            handle: server.handle,
            turns: Semaphore::new(COMMANDS_AT_ONCE),
            account: OnceCell::new(),
            _socket: server.socket,
        })
    }

    /// Opens a stream that speaks SFTP. No command runs for it, so this also
    /// works for accounts that may only transfer files.
    pub async fn open_sftp(&self) -> Result<impl AsyncRead + AsyncWrite + Unpin + Send + use<>> {
        let mut channel = self
            .handle
            .channel_open_session()
            .await
            .map_err(|error| connection_error(&error))?;
        channel
            .request_subsystem(true, "sftp")
            .await
            .map_err(|error| connection_error(&error))?;
        loop {
            match channel.wait().await {
                Some(ChannelMsg::Success) => return Ok(channel.into_stream()),
                Some(ChannelMsg::WindowAdjusted { .. }) => {}
                None if self.is_closed() => return Err(connection_error(&Error::Disconnect)),
                _ => {
                    return Err(WpKeepError::harmless(
                        ErrorCode::Unsupported,
                        "This server doesn't offer SFTP to this account.",
                    ));
                }
            }
        }
    }

    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.handle.is_closed()
    }

    /// Safe to call more than once.
    pub async fn close(&self) {
        let _ = self
            .handle
            .disconnect(Disconnect::ByApplication, "", "")
            .await;
    }
}

async fn login(profile: &ConnectionProfile, authentication: &dyn Authentication) -> Result<Login> {
    let credential = profile.credential.ok_or_else(|| {
        WpKeepError::harmless(
            ErrorCode::CredentialNotFound,
            "Add a password or a private key for this connection.",
        )
        .with_action(UserAction::UpdateCredentials)
    })?;
    let purpose = Purpose {
        site_id: profile.site_id,
        profile_id: profile.id,
        adapter: profile.kind.clone(),
    };
    Login::read(authentication.lease(credential, &purpose).await?)
}

async fn connect(to: &Destination, host_keys: &Arc<HostKeys>) -> Result<Connected> {
    let trusted = host_keys.trusted(&to.server).await?;
    let first = connect_with(to, host_keys, algorithms(trusted.as_ref())).await;
    match first {
        // The server no longer has the kind of key that WPKeep knows. Asking
        // for any kind shows the new key, which is then reported as a change.
        Err(Stop::Library(Error::NoCommonAlgo {
            kind: AlgorithmKind::Key,
            ..
        })) if trusted.is_some() => connect_with(to, host_keys, algorithms(None)).await,
        other => other,
    }
    .map_err(Stop::report)
}

async fn connect_with(
    to: &Destination,
    host_keys: &Arc<HostKeys>,
    algorithms: Cow<'static, [Algorithm]>,
) -> std::result::Result<Connected, Stop> {
    let mut config = client::Config::default();
    config.preferred.key = algorithms;
    config.keepalive_interval = Some(KEEP_ALIVE);
    config.keepalive_max = MISSED_ANSWERS;

    let gate = Gate {
        server: to.server.clone(),
        host_keys: host_keys.clone(),
    };
    let (stream, socket) = reach(to).await.map_err(Stop::Refused)?;
    let handle = client::connect_stream(Arc::new(config), stream, gate).await?;
    Ok(Connected { handle, socket })
}

async fn reach(to: &Destination) -> Result<(TcpStream, Socket)> {
    let server = &to.server;
    let addresses: Vec<_> = lookup_host((server.host(), server.port()))
        .await
        .map_err(|_| no_such_name())?
        .collect();
    if addresses.is_empty() {
        return Err(no_such_name());
    }
    let stream = TcpStream::connect(addresses.as_slice())
        .await
        .map_err(|error| {
            tracing::info!(kind = ?error.kind(), "could not reach the server");
            WpKeepError::harmless(
                ErrorCode::ConnectionLost,
                format!("Nothing answered at {server}."),
            )
        })?;
    // Commands are short, so waiting to fill a packet only slows them down.
    let _ = stream.set_nodelay(true);
    let split = || {
        let stream = stream.into_std()?;
        let socket = Socket(stream.try_clone()?);
        Ok::<_, std::io::Error>((TcpStream::from_std(stream)?, socket))
    };
    split()
        .map_err(|_| WpKeepError::harmless(ErrorCode::ConnectionLost, "The connection was lost."))
}

fn no_such_name() -> WpKeepError {
    WpKeepError::harmless(ErrorCode::DnsFailed, "The server's name couldn't be found.")
}

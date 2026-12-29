//! An SSH server inside the test, so that every system can run these tests.
#![allow(clippy::unwrap_used, dead_code)]

use std::{
    borrow::Cow,
    collections::BTreeMap,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use russh::{
    MethodKind, MethodSet,
    keys::{Algorithm, PrivateKey},
    server::{self, Auth},
};
use tokio::{net::TcpListener, task::JoinHandle, time::Instant};
use wpkeep_core::{
    connections::HostKeys,
    contracts::{
        AdapterKind, ConnectionProfile, CredentialKind, CredentialRef, ErrorCode, ProfileId,
        ProfileState, Result, RunContext, RunId, SecretBytes, ServerAddress, SiteId, WpKeepError,
    },
};
use wpkeep_ssh::{SshConnection, unlock_key};
use wpkeep_testkit::{FakeAuthentication, FakeStore, SECRET_MARKER};

pub fn password() -> String {
    format!("{SECRET_MARKER}-password")
}

pub fn key_file(name: &str) -> SecretBytes {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/keys/");
    SecretBytes::new(std::fs::read(format!("{folder}{name}")).unwrap())
}

pub fn key(name: &str) -> PrivateKey {
    PrivateKey::from_openssh(key_file(name).expose()).unwrap()
}

/// How the test server treats logins.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    /// Passwords, and the key `ed25519`, `ecdsa` or `rsa`.
    Usual,
    KeysOnly,
    /// Ends the connection instead of answering a login.
    HangsUp,
    /// Passwords only as an answer to a question.
    Questions,
    /// A code after the password, in the same question round.
    PasswordAndCode,
    /// A second method after the right password or key.
    TwoMethods,
}

/// What the test server does with one command.
#[derive(Clone, Default)]
pub struct Reply {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub ending: Ending,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Ending {
    #[default]
    Success,
    Exit(u32),
    /// Ended by a signal.
    Killed,
    /// Never ends on its own.
    Hangs,
    /// The channel closes and nobody says how it went.
    Silence,
    /// The server refuses to run anything.
    NotAllowed,
}

pub type Shell = Arc<dyn Fn(&str) -> Reply + Send + Sync>;

#[derive(Clone)]
struct Session {
    rule: Rule,
    seen: Arc<Mutex<Vec<String>>>,
    shell: Shell,
    commands: Arc<Mutex<Commands>>,
}

/// What reached the test server's shell.
#[derive(Clone, Default)]
pub struct Commands {
    pub lines: Vec<String>,
    pub stopped: usize,
    pub running: usize,
    pub most_at_once: usize,
}

pub struct TestServer {
    pub address: SocketAddr,
    seen: Arc<Mutex<Vec<String>>>,
    commands: Arc<Mutex<Commands>>,
    task: JoinHandle<()>,
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl TestServer {
    pub async fn start(rule: Rule, host_keys: &[&str]) -> Self {
        Self::start_at("127.0.0.1:0", rule, host_keys, None).await
    }

    /// Lets commands run, and `shell` decides what they print.
    pub async fn with_shell(shell: impl Fn(&str) -> Reply + Send + Sync + 'static) -> Self {
        Self::launch(
            "127.0.0.1:0",
            Rule::Usual,
            &["ed25519"],
            None,
            Arc::new(shell),
        )
        .await
    }

    /// Like [`Self::start`], at an address used before, or with other host
    /// key algorithms than usual.
    pub async fn start_at(
        address: &str,
        rule: Rule,
        host_keys: &[&str],
        algorithms: Option<Vec<Algorithm>>,
    ) -> Self {
        let nothing = Arc::new(|_: &str| Reply::default());
        Self::launch(address, rule, host_keys, algorithms, nothing).await
    }

    async fn launch(
        address: &str,
        rule: Rule,
        host_keys: &[&str],
        algorithms: Option<Vec<Algorithm>>,
        shell: Shell,
    ) -> Self {
        let mut config = server::Config::default();
        config.keys = host_keys.iter().map(|name| key(name)).collect();
        config.auth_rejection_time = Duration::ZERO;
        config.auth_rejection_time_initial = Some(Duration::ZERO);
        config.methods = match rule {
            Rule::Questions | Rule::PasswordAndCode => {
                MethodSet::from([MethodKind::KeyboardInteractive].as_slice())
            }
            Rule::KeysOnly => MethodSet::from([MethodKind::PublicKey].as_slice()),
            _ => MethodSet::from([MethodKind::PublicKey, MethodKind::Password].as_slice()),
        };
        if let Some(algorithms) = algorithms {
            config.preferred.key = Cow::Owned(algorithms);
        }

        let config = Arc::new(config);
        let listener = TcpListener::bind(address).await.unwrap();
        let address = listener.local_addr().unwrap();
        let seen = Arc::<Mutex<Vec<String>>>::default();
        let commands = Arc::<Mutex<Commands>>::default();
        let session = Session {
            rule,
            seen: seen.clone(),
            shell,
            commands: commands.clone(),
        };
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (config, session) = (config.clone(), session.clone());
                tokio::spawn(async move {
                    if let Ok(running) = server::run_stream(config, stream, session).await {
                        let _ = running.await;
                    }
                });
            }
        });
        Self {
            address,
            seen,
            commands,
            task,
        }
    }

    /// Every login that arrived, in order.
    pub fn logins(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }

    pub fn commands(&self) -> Commands {
        self.commands.lock().unwrap().clone()
    }
}

impl Session {
    fn answer(&self, right: bool) -> Auth {
        if right && self.rule != Rule::TwoMethods {
            return Auth::Accept;
        }
        Auth::Reject {
            proceed_with_methods: None,
            partial_success: right,
        }
    }

    fn note(&self, login: String) {
        self.seen.lock().unwrap().push(login);
    }
}

impl server::Handler for Session {
    type Error = russh::Error;

    async fn auth_password(
        &mut self,
        user: &str,
        given: &str,
    ) -> std::result::Result<Auth, Self::Error> {
        self.note(format!("password for {user}"));
        if self.rule == Rule::HangsUp {
            return Err(russh::Error::Disconnect);
        }
        Ok(self.answer(given == password()))
    }

    async fn auth_publickey(
        &mut self,
        user: &str,
        given: server::VerifiedPublicKey<'_>,
    ) -> std::result::Result<Auth, Self::Error> {
        self.note(format!("{} for {user}", given.algorithm));
        let known = ["ed25519", "ecdsa", "rsa"]
            .iter()
            .any(|name| key(name).public_key().key_data() == given.public_key.key_data());
        Ok(self.answer(known))
    }

    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        user: &str,
        _: &str,
        response: Option<server::Response<'a>>,
    ) -> std::result::Result<Auth, Self::Error> {
        let Some(response) = response else {
            let mut prompts = vec![(Cow::Borrowed("Password: "), false)];
            if self.rule == Rule::PasswordAndCode {
                prompts.push((Cow::Borrowed("Code: "), true));
            }
            return Ok(Auth::Partial {
                name: Cow::Borrowed(""),
                instructions: Cow::Borrowed(""),
                prompts: Cow::Owned(prompts),
            });
        };
        let answers: Vec<_> = response.collect();
        self.note(format!("{} answers for {user}", answers.len()));
        Ok(self.answer(answers == [password().as_bytes()]))
    }

    async fn channel_open_session(
        &mut self,
        _: russh::Channel<server::Msg>,
        reply: server::ChannelOpenHandle,
        _: &mut server::Session,
    ) -> std::result::Result<(), Self::Error> {
        reply.accept().await;
        Ok(())
    }

    async fn exec_request(
        &mut self,
        channel: russh::ChannelId,
        line: &[u8],
        session: &mut server::Session,
    ) -> std::result::Result<(), Self::Error> {
        let line = String::from_utf8(line.to_vec()).unwrap();
        let reply = (self.shell)(&line);
        if reply.ending == Ending::NotAllowed {
            return session.channel_failure(channel);
        }
        {
            let mut commands = self.commands.lock().unwrap();
            commands.lines.push(line);
            commands.running += 1;
            commands.most_at_once = commands.most_at_once.max(commands.running);
        }
        session.channel_success(channel)?;
        let handle = session.handle();
        let commands = self.commands.clone();
        tokio::spawn(async move {
            // Long enough for commands sent together to overlap.
            tokio::time::sleep(Duration::from_millis(20)).await;
            let _ = handle.data(channel, reply.stdout).await;
            let _ = handle.extended_data(channel, 1, reply.stderr).await;
            let _ = match reply.ending {
                Ending::Success => handle.exit_status_request(channel, 0).await,
                Ending::Exit(code) => handle.exit_status_request(channel, code).await,
                Ending::Killed => {
                    let none = String::new;
                    handle
                        .exit_signal_request(channel, russh::Sig::KILL, false, none(), none())
                        .await
                }
                Ending::Hangs => return,
                Ending::Silence | Ending::NotAllowed => Ok(()),
            };
            commands.lock().unwrap().running -= 1;
            let _ = handle.close(channel).await;
        });
        Ok(())
    }

    async fn channel_eof(
        &mut self,
        _: russh::ChannelId,
        _: &mut server::Session,
    ) -> std::result::Result<(), Self::Error> {
        let mut commands = self.commands.lock().unwrap();
        // The first check never needs any input.
        if commands.lines.len() > 1 {
            commands.stopped += 1;
        }
        Ok(())
    }
}

/// One site's side of a connection.
pub struct Client {
    pub host_keys: Arc<HostKeys>,
    pub logins: Arc<FakeAuthentication>,
    pub profile: ConnectionProfile,
}

impl Client {
    pub fn new(address: SocketAddr) -> Self {
        Self::sharing(
            address,
            Arc::new(HostKeys::new(Arc::new(FakeStore::default()))),
        )
    }

    pub fn sharing(address: SocketAddr, host_keys: Arc<HostKeys>) -> Self {
        let settings = [
            ("host", address.ip().to_string()),
            ("port", address.port().to_string()),
            ("user", "site".to_owned()),
            ("path", "/srv/site".to_owned()),
        ];
        Self {
            host_keys,
            logins: Arc::default(),
            profile: ConnectionProfile {
                id: ProfileId::random(),
                site_id: SiteId::random(),
                kind: AdapterKind::SSH,
                enabled: true,
                credential: None,
                settings: BTreeMap::from(settings.map(|(name, value)| (name.to_owned(), value))),
                state: ProfileState::Unverified,
                last_error: None,
                last_checked_at: None,
            },
        }
    }

    pub fn use_password(&mut self, password: &str) {
        self.use_login(CredentialKind::Password, password);
    }

    pub fn use_key(&mut self, name: &str) {
        let key = unlock_key(&key_file(name), None).unwrap();
        self.use_login(
            CredentialKind::SshPrivateKey,
            str::from_utf8(key.expose()).unwrap(),
        );
    }

    fn use_login(&mut self, kind: CredentialKind, secret: &str) {
        self.profile.credential = Some(self.logins.add_kind(self.profile.site_id, kind, secret));
    }

    pub fn borrow_login(&mut self, credential: CredentialRef) {
        self.profile.credential = Some(credential);
    }

    pub fn server(&self) -> ServerAddress {
        let setting = |name| self.profile.settings[name].as_str();
        ServerAddress::new(setting("host"), setting("port").parse().unwrap()).unwrap()
    }

    pub async fn open_within(&self, context: &RunContext) -> Result<SshConnection> {
        let result = SshConnection::open(
            &self.profile,
            self.logins.as_ref(),
            &self.host_keys,
            context,
        )
        .await;
        if let Err(error) = &result {
            assert!(!format!("{error:?}").contains(SECRET_MARKER));
            assert!(!error.message.is_empty());
        }
        result
    }

    pub async fn open(&self) -> Result<SshConnection> {
        self.open_within(&context(Duration::from_secs(20))).await
    }

    pub async fn error(&self) -> WpKeepError {
        match self.open().await {
            Ok(_) => panic!("the connection should have failed"),
            Err(error) => error,
        }
    }

    /// Does what the user does after looking at the fingerprint.
    pub async fn accept_server(&self) {
        let code = self.error().await.code;
        assert!(matches!(
            code,
            ErrorCode::HostKeyUnknown | ErrorCode::HostKeyChanged
        ));
        let server = self.server();
        let shown = self.host_keys.waiting(&server).unwrap().fingerprint;
        self.host_keys.accept(&server, &shown).await.unwrap();
    }
}

pub fn context(limit: Duration) -> RunContext {
    RunContext::new(RunId::random(), Instant::now() + limit)
}

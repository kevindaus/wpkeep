//! A server inside the test that only transfers files, so that every system
//! can run these tests. Its files are in memory.
#![allow(clippy::unwrap_used, dead_code)]

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
    time::Duration,
};

use russh::{
    Channel, ChannelId,
    keys::{PrivateKey, ssh_key::private::Ed25519Keypair},
    server::{self, Auth},
};
use russh_sftp::protocol::{
    Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, SftpHandle, SftpString, Status,
    StatusCode,
};
use tokio::{net::TcpListener, task::JoinHandle, time::Instant};
use wpkeep_core::{
    connections::HostKeys,
    contracts::{
        Adapter, AdapterKind, AdapterSession, ConnectionProfile, CredentialKind, ErrorCode,
        ProfileId, ProfileState, Result, RunContext, RunId, SiteId,
    },
};
use wpkeep_sftp::{SftpAdapter, SftpSettings};
use wpkeep_testkit::{FakeAuthentication, FakeStore, SECRET_MARKER};

/// Less than WPKeep asks for, as servers may answer.
const READ_AT_ONCE: usize = 20_000;
/// Servers split large folders into several answers.
const NAMES_AT_ONCE: usize = 500;

pub fn password() -> String {
    format!("{SECRET_MARKER}-password")
}

#[derive(Clone, Debug)]
pub enum Node {
    File(Vec<u8>),
    Folder,
    Link(Vec<u8>),
    Pipe,
}

/// What the server does differently from others.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Habit {
    #[default]
    None,
    /// Gives a path back without following the links in it.
    KeepsLinks,
    /// Prints text before it speaks SFTP.
    Greets,
    NoSftp,
    /// Ends the connection at the first listing.
    HangsUp,
}

#[derive(Default)]
pub struct Disk {
    pub nodes: BTreeMap<Vec<u8>, Node>,
    /// May not be read.
    pub closed: Vec<Vec<u8>>,
    pub open: usize,
}

impl Disk {
    /// Adds the folders above as well.
    pub fn put(&mut self, path: impl AsRef<[u8]>, node: Node) {
        let path = path.as_ref();
        for (at, _) in path.iter().enumerate().filter(|(_, byte)| **byte == b'/') {
            let above = if at == 0 { &path[..1] } else { &path[..at] };
            self.nodes.entry(above.to_vec()).or_insert(Node::Folder);
        }
        self.nodes.insert(path.to_vec(), node);
    }

    pub fn site(&mut self, folder: &str, database: &str) {
        let config = format!(
            "<?php\ndefine('DB_NAME', '{database}');\ndefine('DB_PASSWORD', '{}');\ndefine('DB_HOST', 'localhost');\n$table_prefix = 'wp_';\n",
            password()
        );
        self.put(format!("{folder}/wp-config.php"), Node::File(config.into()));
        self.put(
            format!("{folder}/wp-load.php"),
            Node::File(b"<?php".to_vec()),
        );
        let version = b"<?php\n$wp_version = '7.0';\n".to_vec();
        self.put(
            format!("{folder}/wp-includes/version.php"),
            Node::File(version),
        );
        self.put(format!("{folder}/wp-content/uploads"), Node::Folder);
    }

    /// The real place of a path. `last` says whether a link at the end counts.
    fn find(&self, path: &[u8], last: bool, depth: usize) -> Option<Vec<u8>> {
        if depth > 10 {
            return None;
        }
        let mut place = b"/".to_vec();
        let parts: Vec<_> = path
            .split(|byte| *byte == b'/')
            .filter(|part| !matches!(*part, b"" | b"."))
            .collect();
        for (at, part) in parts.iter().enumerate() {
            if *part == b".." {
                let end = place.iter().rposition(|byte| *byte == b'/').unwrap();
                place.truncate(end.max(1));
                continue;
            }
            let above = place.clone();
            if place != b"/" {
                place.push(b'/');
            }
            place.extend_from_slice(part);
            if let Node::Link(target) = self.nodes.get(&place)?
                && (last || at + 1 < parts.len())
            {
                let to = if target.starts_with(b"/") {
                    target.clone()
                } else {
                    [above.as_slice(), b"/", target].concat()
                };
                place = self.find(&to, true, depth + 1)?;
            }
        }
        self.nodes.contains_key(&place).then_some(place)
    }
}

pub struct TestServer {
    pub disk: Arc<Mutex<Disk>>,
    pub client: Client,
    commands: Arc<Mutex<usize>>,
    task: JoinHandle<()>,
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl TestServer {
    /// A login starts in `/home/site`, and the site is in `public_html` there.
    pub async fn start(habit: Habit) -> Self {
        let mut disk = Disk::default();
        disk.site("/home/site/public_html", "shop");
        let disk = Arc::new(Mutex::new(disk));
        let commands = Arc::<Mutex<usize>>::default();

        let mut config = server::Config::default();
        config.keys = vec![PrivateKey::from(Ed25519Keypair::from_seed(&[7; 32]))];
        config.auth_rejection_time = Duration::ZERO;
        config.auth_rejection_time_initial = Some(Duration::ZERO);
        let config = Arc::new(config);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (shared, counted) = (disk.clone(), commands.clone());
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let config = config.clone();
                let session = Session {
                    disk: shared.clone(),
                    commands: counted.clone(),
                    habit,
                    channels: HashMap::new(),
                };
                tokio::spawn(async move {
                    if let Ok(running) = server::run_stream(config, stream, session).await {
                        let _ = running.await;
                    }
                });
            }
        });
        let mut client = Client::new("127.0.0.1", port, "site", "/home/site/public_html");
        client.use_password(&password());
        client.accept_server().await;
        Self {
            disk,
            client,
            commands,
            task,
        }
    }

    pub fn put(&self, path: impl AsRef<[u8]>, node: Node) {
        self.disk.lock().unwrap().put(path, node);
    }

    pub fn commands(&self) -> usize {
        *self.commands.lock().unwrap()
    }
}

struct Session {
    disk: Arc<Mutex<Disk>>,
    commands: Arc<Mutex<usize>>,
    habit: Habit,
    channels: HashMap<ChannelId, Channel<server::Msg>>,
}

impl server::Handler for Session {
    type Error = russh::Error;

    async fn auth_password(&mut self, _: &str, given: &str) -> Result<Auth, Self::Error> {
        Ok(if given == password() {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<server::Msg>,
        reply: server::ChannelOpenHandle,
        _: &mut server::Session,
    ) -> Result<(), Self::Error> {
        self.channels.insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }

    async fn exec_request(
        &mut self,
        channel: ChannelId,
        _: &[u8],
        session: &mut server::Session,
    ) -> Result<(), Self::Error> {
        *self.commands.lock().unwrap() += 1;
        session.channel_failure(channel)
    }

    async fn subsystem_request(
        &mut self,
        id: ChannelId,
        name: &str,
        session: &mut server::Session,
    ) -> Result<(), Self::Error> {
        let channel = self.channels.remove(&id).unwrap();
        if name != "sftp" || self.habit == Habit::NoSftp {
            return session.channel_failure(id);
        }
        session.channel_success(id)?;
        if self.habit == Habit::Greets {
            session.data(id, b"Welcome to this server\n".to_vec())?;
        }
        let files = Files {
            disk: self.disk.clone(),
            habit: self.habit,
            session: session.handle(),
            told: HashMap::new(),
        };
        // Not awaited, because the connection has to go on.
        russh_sftp::server::run(channel.into_stream(), files).await;
        Ok(())
    }
}

struct Files {
    disk: Arc<Mutex<Disk>>,
    habit: Habit,
    session: server::Handle,
    /// How many names of each open folder were given already.
    told: HashMap<Vec<u8>, usize>,
}

impl Files {
    fn about(&self, place: &[u8]) -> FileAttributes {
        let (mode, size) = match &self.disk.lock().unwrap().nodes[place] {
            Node::File(bytes) => (0o100_640, bytes.len() as u64),
            Node::Folder => (0o040_755, 4096),
            Node::Link(target) => (0o120_777, target.len() as u64),
            Node::Pipe => (0o010_600, 0),
        };
        FileAttributes {
            size: Some(size),
            permissions: Some(mode),
            mtime: Some(1_700_000_000),
            ..FileAttributes::empty()
        }
    }

    fn find(&self, path: &[u8], last: bool) -> Result<Vec<u8>, StatusCode> {
        let disk = self.disk.lock().unwrap();
        disk.find(&complete(path), last, 0)
            .ok_or(StatusCode::NoSuchFile)
    }

    fn may_read(&self, place: &[u8]) -> Result<(), StatusCode> {
        let mut disk = self.disk.lock().unwrap();
        if disk.closed.iter().any(|closed| closed == place) {
            return Err(StatusCode::PermissionDenied);
        }
        disk.open += 1;
        Ok(())
    }
}

fn complete(path: &[u8]) -> Vec<u8> {
    if path.starts_with(b"/") {
        path.to_vec()
    } else {
        [b"/home/site/", path].concat()
    }
}

impl russh_sftp::server::Handler for Files {
    type Error = StatusCode;

    fn unimplemented(&self) -> StatusCode {
        StatusCode::OpUnsupported
    }

    async fn realpath(&mut self, id: u32, path: SftpString) -> Result<Name, StatusCode> {
        let place = if self.habit == Habit::KeepsLinks {
            complete(&path)
        } else {
            self.find(&path, true)?
        };
        Ok(Name {
            id,
            files: vec![File::dummy(place)],
        })
    }

    async fn stat(&mut self, id: u32, path: SftpString) -> Result<Attrs, StatusCode> {
        let attrs = self.about(&self.find(&path, true)?);
        Ok(Attrs { id, attrs })
    }

    async fn lstat(&mut self, id: u32, path: SftpString) -> Result<Attrs, StatusCode> {
        let attrs = self.about(&self.find(&path, false)?);
        Ok(Attrs { id, attrs })
    }

    async fn readlink(&mut self, id: u32, path: SftpString) -> Result<Name, StatusCode> {
        let place = self.find(&path, false)?;
        match &self.disk.lock().unwrap().nodes[&place] {
            Node::Link(target) => Ok(Name {
                id,
                files: vec![File::dummy(target.clone())],
            }),
            _ => Err(StatusCode::Failure),
        }
    }

    async fn opendir(&mut self, id: u32, path: SftpString) -> Result<Handle, StatusCode> {
        if self.habit == Habit::HangsUp {
            let _ = self
                .session
                .disconnect(
                    russh::Disconnect::ByApplication,
                    String::new(),
                    String::new(),
                )
                .await;
        }
        let place = self.find(&path, true)?;
        self.may_read(&place)?;
        Ok(Handle {
            id,
            handle: place.into(),
        })
    }

    async fn readdir(&mut self, id: u32, handle: SftpHandle) -> Result<Name, StatusCode> {
        let folder = handle.as_bytes().to_vec();
        let told = self.told.entry(folder.clone()).or_default();
        let skipped = *told;
        *told += NAMES_AT_ONCE;
        let above = if folder == b"/" { Vec::new() } else { folder };
        let start = [above.as_slice(), b"/"].concat();
        let names: Vec<_> = {
            let disk = self.disk.lock().unwrap();
            let below = disk.nodes.range(start.clone()..);
            below
                .map(|(place, _)| place.clone())
                .take_while(|place| place.starts_with(&start))
                .filter(|place| {
                    let name = &place[start.len()..];
                    !name.is_empty() && !name.contains(&b'/')
                })
                .collect()
        };
        let mut files = Vec::new();
        if skipped == 0 {
            files.extend([File::dummy("."), File::dummy("..")]);
        } else if skipped >= names.len() {
            return Err(StatusCode::Eof);
        }
        for place in names.into_iter().skip(skipped).take(NAMES_AT_ONCE) {
            files.push(File::new(&place[start.len()..], self.about(&place)));
        }
        Ok(Name { id, files })
    }

    async fn open(
        &mut self,
        id: u32,
        path: SftpString,
        flags: OpenFlags,
        _: FileAttributes,
    ) -> Result<Handle, StatusCode> {
        assert_eq!(flags.bits(), OpenFlags::READ.bits(), "only reads");
        let place = self.find(&path, true)?;
        self.may_read(&place)?;
        Ok(Handle {
            id,
            handle: place.into(),
        })
    }

    async fn read(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        len: u32,
    ) -> Result<Data, StatusCode> {
        let disk = self.disk.lock().unwrap();
        let Node::File(bytes) = &disk.nodes[handle.as_bytes()] else {
            return Err(StatusCode::Failure);
        };
        let from = usize::try_from(offset).unwrap();
        if from >= bytes.len() {
            return Err(StatusCode::Eof);
        }
        let end = bytes.len().min(from + (len as usize).min(READ_AT_ONCE));
        Ok(Data {
            id,
            data: bytes[from..end].to_vec(),
        })
    }

    async fn close(&mut self, id: u32, handle: SftpHandle) -> Result<Status, StatusCode> {
        self.told.remove(handle.as_bytes());
        self.disk.lock().unwrap().open -= 1;
        Ok(Status {
            id,
            status_code: StatusCode::Ok,
            error_message: String::new(),
            language_tag: String::new(),
        })
    }
}

/// One site's side of a connection.
pub struct Client {
    pub host_keys: Arc<HostKeys>,
    pub logins: Arc<FakeAuthentication>,
    pub profile: ConnectionProfile,
}

impl Client {
    pub fn new(host: &str, port: u16, user: &str, path: &str) -> Self {
        let settings = [
            ("host", host.to_owned()),
            ("port", port.to_string()),
            ("user", user.to_owned()),
            ("path", path.to_owned()),
        ];
        Self {
            host_keys: Arc::new(HostKeys::new(Arc::new(FakeStore::default()))),
            logins: Arc::default(),
            profile: ConnectionProfile {
                id: ProfileId::random(),
                site_id: SiteId::random(),
                kind: AdapterKind::SFTP,
                enabled: true,
                credential: None,
                settings: BTreeMap::from(settings.map(|(name, value)| (name.to_owned(), value))),
                state: ProfileState::Unverified,
                last_error: None,
                last_checked_at: None,
            },
        }
    }

    pub fn set(&mut self, name: &str, value: &str) {
        self.profile.settings.insert(name.into(), value.into());
    }

    pub fn use_password(&mut self, password: &str) {
        let site = self.profile.site_id;
        let login = self
            .logins
            .add_kind(site, CredentialKind::Password, password);
        self.profile.credential = Some(login);
    }

    pub fn adapter(&self) -> SftpAdapter {
        SftpAdapter::new(self.host_keys.clone())
    }

    pub async fn open(&self) -> Result<Box<dyn AdapterSession>> {
        self.adapter()
            .open(&self.profile, self.logins.clone(), &context())
            .await
    }

    /// Does what the user does after looking at the fingerprint.
    pub async fn accept_server(&self) {
        let error = self.open().await.err().unwrap();
        assert_eq!(error.code, ErrorCode::HostKeyUnknown);
        let server = SftpSettings::read(&self.profile.settings)
            .unwrap()
            .to
            .server;
        let shown = self.host_keys.waiting(&server).unwrap().fingerprint;
        self.host_keys.accept(&server, &shown).await.unwrap();
    }
}

pub fn context() -> RunContext {
    RunContext::new(RunId::random(), Instant::now() + Duration::from_secs(30))
}

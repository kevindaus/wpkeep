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
    Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, Packet, SftpHandle, SftpString,
    Status, StatusCode, Version,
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
    /// Can't put a file in the place of another in one step.
    NoSwitch,
}

/// When the connection ends, counted in requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cut {
    /// The request never arrives.
    Before(usize),
    /// It is carried out, but the answer never arrives.
    After(usize),
}

/// The account that every login has.
pub const ACCOUNT: u32 = 1000;

#[derive(Default)]
pub struct Disk {
    pub nodes: BTreeMap<Vec<u8>, Node>,
    /// May not be read.
    pub closed: Vec<Vec<u8>>,
    pub open: usize,
    /// Owner, group and rights, where they aren't the usual ones.
    pub about: BTreeMap<Vec<u8>, (u32, u32, u32)>,
    pub cut: Option<Cut>,
    /// Accepts files, but not what is in them.
    pub is_full: bool,
    /// Folders in which nothing can be changed.
    pub locked: Vec<Vec<u8>>,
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

    pub fn content(&self, path: &str) -> Option<Vec<u8>> {
        match self.nodes.get(path.as_bytes())? {
            Node::File(bytes) => Some(bytes.clone()),
            _ => None,
        }
    }

    pub fn names(&self) -> Vec<String> {
        let names = self.nodes.keys();
        names
            .map(|name| String::from_utf8_lossy(name).into_owned())
            .collect()
    }

    fn rights(&self, place: &[u8]) -> (u32, u32, u32) {
        let usual = match &self.nodes[place] {
            Node::File(_) => 0o640,
            Node::Folder => 0o755,
            Node::Link(_) => 0o777,
            Node::Pipe => 0o600,
        };
        let about = self.about.get(place);
        about.copied().unwrap_or((ACCOUNT, ACCOUNT, usual))
    }

    /// Moves a file or a folder with everything in it.
    fn carry(&mut self, from: &[u8], to: &[u8]) {
        let inside = [from, b"/"].concat();
        let moved: Vec<_> = self
            .nodes
            .keys()
            .filter(|place| *place == from || place.starts_with(&inside))
            .cloned()
            .collect();
        for old in moved {
            let new = [to, &old[from.len()..]].concat();
            let node = self.nodes.remove(&old).unwrap();
            self.nodes.insert(new.clone(), node);
            self.about.remove(&new);
            if let Some(about) = self.about.remove(&old) {
                self.about.insert(new, about);
            }
        }
    }

    fn has_inside(&self, folder: &[u8]) -> bool {
        let inside = [folder, b"/"].concat();
        self.nodes.keys().any(|place| place.starts_with(&inside))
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
        let disk = self.disk.lock().unwrap();
        let (kind, size) = match &disk.nodes[place] {
            Node::File(bytes) => (0o100_000, bytes.len() as u64),
            Node::Folder => (0o040_000, 4096),
            Node::Link(target) => (0o120_000, target.len() as u64),
            Node::Pipe => (0o010_000, 0),
        };
        let (uid, gid, rights) = disk.rights(place);
        FileAttributes {
            size: Some(size),
            uid: Some(uid),
            gid: Some(gid),
            permissions: Some(kind | rights),
            mtime: Some(1_700_000_000),
            ..FileAttributes::empty()
        }
    }

    fn find(&self, path: &[u8], last: bool) -> Result<Vec<u8>, StatusCode> {
        let disk = self.disk.lock().unwrap();
        disk.find(&complete(path), last, 0)
            .ok_or(StatusCode::NoSuchFile)
    }

    /// Counts a request. Never returns if the connection ends before it.
    async fn arrives(&self) -> bool {
        let cut = {
            let mut disk = self.disk.lock().unwrap();
            match &mut disk.cut {
                Some(Cut::Before(0)) => Some(true),
                Some(Cut::After(0)) => Some(false),
                Some(Cut::Before(left) | Cut::After(left)) => {
                    *left -= 1;
                    None
                }
                None => None,
            }
        };
        if cut == Some(true) {
            self.hang_up().await;
        }
        cut.is_some()
    }

    async fn hang_up(&self) {
        let reason = russh::Disconnect::ByApplication;
        let _ = self
            .session
            .disconnect(reason, String::new(), String::new())
            .await;
        std::future::pending::<()>().await;
    }

    /// Carries out a request that changes something.
    async fn change(
        &self,
        id: u32,
        work: impl FnOnce(&mut Disk) -> Result<(), StatusCode> + Send,
    ) -> Result<Status, StatusCode> {
        let is_last = self.arrives().await;
        let done = work(&mut self.disk.lock().unwrap());
        if is_last {
            self.hang_up().await;
        }
        done.map(|()| Status {
            id,
            status_code: StatusCode::Ok,
            error_message: String::new(),
            language_tag: String::new(),
        })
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

/// A place for something new, in a folder that is there.
fn new_place(disk: &Disk, path: &[u8]) -> Result<Vec<u8>, StatusCode> {
    let path = complete(path);
    let at = path.iter().rposition(|byte| *byte == b'/').unwrap();
    let folder = disk
        .find(&path[..at.max(1)], true, 0)
        .ok_or(StatusCode::NoSuchFile)?;
    if disk.locked.contains(&folder) {
        return Err(StatusCode::PermissionDenied);
    }
    Ok([&folder, &path[at..]].concat())
}

fn old_place(disk: &Disk, path: &[u8]) -> Result<Vec<u8>, StatusCode> {
    let place = new_place(disk, path)?;
    if disk.nodes.contains_key(&place) {
        Ok(place)
    } else {
        Err(StatusCode::NoSuchFile)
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

    async fn init(&mut self, _: u32, _: HashMap<String, String>) -> Result<Version, StatusCode> {
        let mut version = Version::new();
        if self.habit != Habit::NoSwitch {
            let name = "posix-rename@openssh.com".to_owned();
            version.extensions.insert(name, "1".to_owned());
        }
        Ok(version)
    }

    async fn write(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, StatusCode> {
        self.change(id, |disk| {
            if disk.is_full {
                return Err(StatusCode::Failure);
            }
            let Some(Node::File(bytes)) = disk.nodes.get_mut(handle.as_bytes()) else {
                return Err(StatusCode::Failure);
            };
            let at = usize::try_from(offset).unwrap();
            bytes.resize(bytes.len().max(at + data.len()), 0);
            bytes[at..at + data.len()].copy_from_slice(&data);
            Ok(())
        })
        .await
    }

    async fn setstat(
        &mut self,
        id: u32,
        path: SftpString,
        attrs: FileAttributes,
    ) -> Result<Status, StatusCode> {
        self.change(id, |disk| {
            let place = old_place(disk, &path)?;
            let (uid, gid, rights) = disk.rights(&place);
            // As if the account were only in its own group.
            if attrs.gid.is_some_and(|wanted| wanted != gid) {
                return Err(StatusCode::PermissionDenied);
            }
            let rights = attrs.permissions.map_or(rights, |wanted| wanted & 0o7777);
            disk.about.insert(place, (uid, gid, rights));
            Ok(())
        })
        .await
    }

    async fn rename(
        &mut self,
        id: u32,
        from: SftpString,
        to: SftpString,
    ) -> Result<Status, StatusCode> {
        self.change(id, |disk| {
            let from = old_place(disk, &from)?;
            let to = new_place(disk, &to)?;
            if disk.nodes.contains_key(&to) {
                return Err(StatusCode::Failure);
            }
            disk.carry(&from, &to);
            Ok(())
        })
        .await
    }

    async fn extended(
        &mut self,
        id: u32,
        request: String,
        data: Vec<u8>,
    ) -> Result<Packet, StatusCode> {
        assert_eq!(request, "posix-rename@openssh.com");
        assert!(self.habit != Habit::NoSwitch, "only when offered");
        let length = |at: usize| u32::from_be_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        let second = 4 + length(0);
        let (from, to) = (&data[4..second], &data[second + 4..]);
        assert_eq!(to.len(), length(second));
        let done = self.change(id, |disk| {
            let from = old_place(disk, from)?;
            let to = new_place(disk, to)?;
            disk.carry(&from, &to);
            Ok(())
        });
        done.await.map(Into::into)
    }

    async fn mkdir(
        &mut self,
        id: u32,
        path: SftpString,
        _: FileAttributes,
    ) -> Result<Status, StatusCode> {
        self.change(id, |disk| {
            let place = new_place(disk, &path)?;
            if disk.nodes.contains_key(&place) {
                return Err(StatusCode::Failure);
            }
            disk.nodes.insert(place, Node::Folder);
            Ok(())
        })
        .await
    }

    /// As OpenSSH reads it, with the target first.
    async fn symlink(
        &mut self,
        id: u32,
        target: SftpString,
        link: SftpString,
    ) -> Result<Status, StatusCode> {
        self.change(id, |disk| {
            let place = new_place(disk, &link)?;
            if disk.nodes.contains_key(&place) {
                return Err(StatusCode::Failure);
            }
            disk.nodes.insert(place, Node::Link(target.to_vec()));
            Ok(())
        })
        .await
    }

    async fn remove(&mut self, id: u32, path: SftpString) -> Result<Status, StatusCode> {
        self.change(id, |disk| {
            let place = old_place(disk, &path)?;
            if matches!(disk.nodes[&place], Node::Folder) {
                return Err(StatusCode::Failure);
            }
            disk.nodes.remove(&place);
            disk.about.remove(&place);
            Ok(())
        })
        .await
    }

    async fn rmdir(&mut self, id: u32, path: SftpString) -> Result<Status, StatusCode> {
        self.change(id, |disk| {
            let place = old_place(disk, &path)?;
            if !matches!(disk.nodes[&place], Node::Folder) || disk.has_inside(&place) {
                return Err(StatusCode::Failure);
            }
            disk.nodes.remove(&place);
            Ok(())
        })
        .await
    }

    async fn realpath(&mut self, id: u32, path: SftpString) -> Result<Name, StatusCode> {
        self.arrives().await;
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
        self.arrives().await;
        let attrs = self.about(&self.find(&path, true)?);
        Ok(Attrs { id, attrs })
    }

    async fn lstat(&mut self, id: u32, path: SftpString) -> Result<Attrs, StatusCode> {
        self.arrives().await;
        let attrs = self.about(&self.find(&path, false)?);
        Ok(Attrs { id, attrs })
    }

    async fn readlink(&mut self, id: u32, path: SftpString) -> Result<Name, StatusCode> {
        self.arrives().await;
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
        self.arrives().await;
        if self.habit == Habit::HangsUp {
            self.hang_up().await;
        }
        let place = self.find(&path, true)?;
        self.may_read(&place)?;
        Ok(Handle {
            id,
            handle: place.into(),
        })
    }

    async fn readdir(&mut self, id: u32, handle: SftpHandle) -> Result<Name, StatusCode> {
        self.arrives().await;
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
        attrs: FileAttributes,
    ) -> Result<Handle, StatusCode> {
        if flags.bits() != OpenFlags::READ.bits() {
            // A file that is there is never opened for writing.
            let new = OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE;
            assert_eq!(flags.bits(), new.bits());
            let rights = attrs.permissions.unwrap() & 0o7777;
            let mut place = Vec::new();
            self.change(id, |disk| {
                place = new_place(disk, &path)?;
                if disk.nodes.contains_key(&place) {
                    return Err(StatusCode::Failure);
                }
                disk.nodes.insert(place.clone(), Node::File(Vec::new()));
                disk.about.insert(place.clone(), (ACCOUNT, ACCOUNT, rights));
                disk.open += 1;
                Ok(())
            })
            .await?;
            let handle = place.into();
            return Ok(Handle { id, handle });
        }
        self.arrives().await;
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
        self.arrives().await;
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

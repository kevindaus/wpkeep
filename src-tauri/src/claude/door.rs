//! Where the extension reaches WPKeep: a socket in the user's own folder, or a
//! named pipe on Windows. Neither can be reached from the network. Each
//! connection carries one question and its answer, as one line of JSON each.

use std::{path::Path, sync::Arc, time::Duration};

use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    sync::Semaphore,
};

use super::{Claude, EXTENSION, Refusal};

const LARGEST_QUESTION: u64 = 64 * 1024;
const LONGEST_QUESTION: Duration = Duration::from_secs(10);
const MOST_QUESTIONS: usize = 16;
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(30);

#[derive(Deserialize)]
struct Question {
    extension: u32,
    tool: String,
    #[serde(default)]
    arguments: Value,
}

/// Opens the door whenever the connection is on.
pub async fn keep(claude: Arc<Claude>, folder: &Path) {
    let mut is_on = claude.is_on.subscribe();
    loop {
        if is_on.wait_for(|is_on| *is_on).await.is_err() {
            return;
        }
        let failed = tokio::select! {
            error = answer_all(&claude, folder) => Some(error),
            _ = async { is_on.wait_for(|is_on| !*is_on).await.is_ok() } => None,
        };
        if let Some(error) = failed {
            tracing::error!(kind = ?error.kind(), "Claude can't reach WPKeep");
            tokio::time::sleep(TRY_AGAIN_AFTER).await;
        }
    }
}

async fn answer_one(claude: &Claude, stream: impl AsyncRead + AsyncWrite + Unpin) {
    let mut stream = BufReader::new(stream);
    let mut line = Vec::new();
    let reading = async {
        (&mut stream)
            .take(LARGEST_QUESTION)
            .read_until(b'\n', &mut line)
            .await
    };
    if !matches!(tokio::time::timeout(LONGEST_QUESTION, reading).await, Ok(Ok(length)) if length > 0)
    {
        return;
    }
    let answer = match ask(claude, &line).await {
        Ok(result) => json!({ "result": result }),
        Err(Refusal(problem)) => json!({ "problem": problem }),
    };
    let mut bytes = answer.to_string().into_bytes();
    bytes.push(b'\n');
    // If the extension is gone, nobody needs the answer.
    if stream.write_all(&bytes).await.is_ok() {
        let _ = stream.flush().await;
        let _ = stream.shutdown().await;
        // Windows drops what wasn't read when WPKeep closes its end first.
        let _ = tokio::time::timeout(LONGEST_QUESTION, stream.read_u8()).await;
    }
}

async fn ask(claude: &Claude, line: &[u8]) -> Result<Value, Refusal> {
    let question: Question = serde_json::from_slice(line)
        .map_err(|_| Refusal::from("WPKeep didn't understand its extension."))?;
    if question.extension != EXTENSION {
        return Err("The WPKeep extension in Claude doesn't fit this version of WPKeep. The user has to connect Claude again in WPKeep's settings.".into());
    }
    claude.answer(&question.tool, question.arguments).await
}

fn room() -> Arc<Semaphore> {
    Arc::new(Semaphore::new(MOST_QUESTIONS))
}

#[cfg(unix)]
mod place {
    use std::{
        fs::{self, DirBuilder, Permissions},
        io::{Error, ErrorKind},
        os::unix::fs::{DirBuilderExt, PermissionsExt},
        path::{Path, PathBuf},
        sync::Arc,
    };

    use tokio::net::UnixListener;

    use super::{Claude, answer_one, room};

    #[must_use]
    pub fn address(folder: &Path) -> PathBuf {
        folder.join("claude").join("wpkeep.sock")
    }

    /// Removes the socket, so that the extension sees at once that the
    /// connection is off.
    struct Bound(PathBuf);

    impl Drop for Bound {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    /// Returns only when it can't go on.
    pub async fn answer_all(claude: &Arc<Claude>, folder: &Path) -> Error {
        let (listener, _bound) = match open(&address(folder)) {
            Ok(open) => open,
            Err(error) => return error,
        };
        let room = room();
        loop {
            let Ok(place) = room.clone().acquire_owned().await else {
                return ErrorKind::Other.into();
            };
            match listener.accept().await {
                Ok((stream, _)) => {
                    let claude = claude.clone();
                    tokio::spawn(async move {
                        answer_one(&claude, stream).await;
                        drop(place);
                    });
                }
                Err(error) => return error,
            }
        }
    }

    /// Other accounts on this computer can't enter the folder, whatever the
    /// rights of the socket itself.
    fn open(path: &Path) -> Result<(UnixListener, Bound), Error> {
        let folder = path.parent().ok_or(ErrorKind::NotFound)?;
        match DirBuilder::new().mode(0o700).create(folder) {
            Err(error) if error.kind() != ErrorKind::AlreadyExists => return Err(error),
            _ => fs::set_permissions(folder, Permissions::from_mode(0o700))?,
        }
        // Only one copy of WPKeep uses this folder, so an old socket is left
        // from a crash.
        match fs::remove_file(path) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let listener = UnixListener::bind(path)?;
        Ok((listener, Bound(path.to_owned())))
    }
}

#[cfg(windows)]
mod place {
    use std::{
        io::{Error, ErrorKind},
        path::{Path, PathBuf},
        sync::Arc,
    };

    use sha2::{Digest, Sha256};
    use tokio::net::windows::named_pipe::ServerOptions;

    use super::{Claude, answer_one, room};

    /// Pipes share one list for the whole computer, so the name comes from the
    /// user's own folder. The extension works it out in the same way.
    #[must_use]
    pub fn address(folder: &Path) -> PathBuf {
        let folder = folder.to_string_lossy().to_ascii_lowercase();
        let digest = Sha256::digest(folder.as_bytes());
        let name: String = digest.iter().take(16).map(|b| format!("{b:02x}")).collect();
        PathBuf::from(format!(r"\\.\pipe\wpkeep-claude-{name}"))
    }

    /// Returns only when it can't go on. Windows lets only this user,
    /// administrators and the system write to the pipe, and without a
    /// question there is no answer.
    pub async fn answer_all(claude: &Arc<Claude>, folder: &Path) -> Error {
        let address = address(folder);
        let room = room();
        // Fails if another program took the name.
        let mut options = ServerOptions::new();
        let mut next = match options.first_pipe_instance(true).create(&address) {
            Ok(pipe) => pipe,
            Err(error) => return error,
        };
        options.first_pipe_instance(false);
        loop {
            let Ok(place) = room.clone().acquire_owned().await else {
                return ErrorKind::Other.into();
            };
            if let Err(error) = next.connect().await {
                return error;
            }
            let pipe = next;
            next = match options.create(&address) {
                Ok(pipe) => pipe,
                Err(error) => return error,
            };
            let claude = claude.clone();
            tokio::spawn(async move {
                answer_one(&claude, pipe).await;
                drop(place);
            });
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// The same example is in claude/src/relay.test.ts.
        #[test]
        fn the_extension_finds_the_same_pipe() {
            assert_eq!(
                address(Path::new(
                    r"C:\Users\Kim\AppData\Roaming\app.wpkeep.desktop"
                )),
                Path::new(r"\\.\pipe\wpkeep-claude-a69f3f80523d46ee7a1d29de69f0a185")
            );
        }
    }
}

pub use place::address;
use place::answer_all;

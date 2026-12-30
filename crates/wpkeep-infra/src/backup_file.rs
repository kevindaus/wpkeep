//! The file that holds one backup of a site. ADR 21 describes the format.
//!
//! It is written from start to end while the data arrives. Every piece is
//! compressed and then encrypted, and carries its place in the file, so a
//! changed, missing, moved or added piece is noticed.

use std::{
    fs::File,
    io::{self, BufReader, BufWriter, ErrorKind, Read, Write},
    path::Path,
};

use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use serde::{Deserialize, Serialize};
use wpkeep_core::{
    contracts::{BackupPart, SecretBytes},
    operations::{BackupScope, SiteBackupInput},
};

use crate::{
    database::keep_private,
    encryption::{Encrypted, decrypt, encrypt, random_key},
    recovery_code::{KeyId, RecoveryCode},
};

const MAGIC: &[u8; 8] = b"WPKEEPB1";
const NONCE_LENGTH: usize = 24;
/// The file's own key, with the proof that it is genuine.
const WRAPPED_KEY_LENGTH: usize = 48;
const PIECE: usize = 1024 * 1024;
/// A piece with its kind and its proof.
const LONGEST_PIECE: usize = PIECE + 64;

const ABOUT: u8 = 0;
const PART: u8 = 1;
const DATA: u8 = 2;
const PART_END: u8 = 3;
const END: u8 = 4;

/// What the file says about itself, so that it makes sense without WPKeep's
/// own data.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupAbout {
    pub site: String,
    pub address: String,
    #[serde(with = "time::serde::rfc3339")]
    pub started_at: time::OffsetDateTime,
    pub wordpress_version: Option<String>,
    /// Which folders and tables were wanted. A restore leaves the others
    /// alone.
    pub copied: SiteBackupInput,
}

#[derive(Serialize, Deserialize)]
struct PartEnd {
    /// Before compression.
    bytes: u64,
}

pub(crate) struct BackupWriter {
    state: State,
}

enum State {
    Between(Pieces),
    Inside(GzEncoder<Pieces>, u64),
    Broken,
}

/// Encrypts one piece after the other.
struct Pieces {
    out: BufWriter<File>,
    key: SecretBytes,
    number: u64,
    held: Vec<u8>,
    size: u64,
}

impl BackupWriter {
    /// Fails if the file exists.
    pub fn create(path: &Path, code: &RecoveryCode, about: &BackupAbout) -> io::Result<Self> {
        let file = File::create_new(path)?;
        keep_private(path).map_err(|_| io::Error::from(ErrorKind::PermissionDenied))?;
        let key = random_key();
        let id = code.id();
        let wrapped =
            encrypt(&code.key(), &key_context(id), key.expose()).map_err(|_| damaged())?;
        let mut out = BufWriter::new(file);
        for part in [&MAGIC[..], &id, &wrapped.nonce, &wrapped.value] {
            out.write_all(part)?;
        }
        let mut pieces = Pieces {
            out,
            key,
            number: 0,
            held: Vec::new(),
            size: 0,
        };
        pieces.seal(ABOUT, &json(about)?)?;
        Ok(Self {
            state: State::Between(pieces),
        })
    }

    pub fn begin(&mut self, part: &BackupPart) -> io::Result<()> {
        let State::Between(mut pieces) = std::mem::replace(&mut self.state, State::Broken) else {
            return Err(damaged());
        };
        pieces.seal(PART, &json(part)?)?;
        self.state = State::Inside(GzEncoder::new(pieces, Compression::fast()), 0);
        Ok(())
    }

    pub fn write(&mut self, data: &[u8]) -> io::Result<()> {
        let State::Inside(encoder, bytes) = &mut self.state else {
            return Err(damaged());
        };
        *bytes += data.len() as u64;
        encoder.write_all(data)
    }

    pub fn end(&mut self) -> io::Result<()> {
        let State::Inside(encoder, bytes) = std::mem::replace(&mut self.state, State::Broken)
        else {
            return Err(damaged());
        };
        let mut pieces = encoder.finish()?;
        pieces.seal_held()?;
        pieces.seal(PART_END, &json(&PartEnd { bytes })?)?;
        self.state = State::Between(pieces);
        Ok(())
    }

    /// Writes the last piece and waits until all of it is on the disk.
    /// Answers the size of the file.
    pub fn finish(self) -> io::Result<u64> {
        let State::Between(mut pieces) = self.state else {
            return Err(damaged());
        };
        pieces.seal(END, &[])?;
        let file = pieces
            .out
            .into_inner()
            .map_err(|error| error.into_error())?;
        file.sync_all()?;
        Ok(file.metadata()?.len())
    }

    /// About how much was written so far.
    pub fn size(&self) -> u64 {
        match &self.state {
            State::Between(pieces) => pieces.size,
            State::Inside(encoder, _) => encoder.get_ref().size,
            State::Broken => 0,
        }
    }
}

impl Pieces {
    fn seal(&mut self, kind: u8, data: &[u8]) -> io::Result<()> {
        let mut text = Vec::with_capacity(data.len() + 1);
        text.push(kind);
        text.extend_from_slice(data);
        let sealed = encrypt(&self.key, &piece_context(self.number, kind == END), &text)
            .map_err(|_| damaged())?;
        let length = u32::try_from(sealed.value.len()).map_err(|_| damaged())?;
        self.out.write_all(&length.to_le_bytes())?;
        self.out.write_all(&sealed.nonce)?;
        self.out.write_all(&sealed.value)?;
        self.number += 1;
        self.size += u64::from(length);
        Ok(())
    }

    fn seal_held(&mut self) -> io::Result<()> {
        if !self.held.is_empty() {
            let data = std::mem::take(&mut self.held);
            self.seal(DATA, &data)?;
        }
        Ok(())
    }
}

impl Write for Pieces {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let taken = data.len().min(PIECE - self.held.len());
        self.held.extend_from_slice(&data[..taken]);
        if self.held.len() == PIECE {
            self.seal_held()?;
        }
        Ok(taken)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Why a file can't be opened.
#[derive(Debug)]
pub(crate) enum OpenError {
    NoBackup,
    /// It needs another recovery code.
    OtherKey,
    Read(io::Error),
}

impl From<io::Error> for OpenError {
    fn from(error: io::Error) -> Self {
        Self::Read(error)
    }
}

pub(crate) struct BackupReader {
    file: BufReader<File>,
    key: SecretBytes,
    number: u64,
    pub about: BackupAbout,
}

impl std::fmt::Debug for BackupReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BackupReader").finish_non_exhaustive()
    }
}

impl BackupReader {
    pub fn open(path: &Path, code: &RecoveryCode) -> Result<Self, OpenError> {
        let mut file = BufReader::new(File::open(path)?);
        let mut magic = [0; MAGIC.len()];
        file.read_exact(&mut magic)
            .map_err(|_| OpenError::NoBackup)?;
        if &magic != MAGIC {
            return Err(OpenError::NoBackup);
        }
        let mut id = KeyId::default();
        file.read_exact(&mut id)?;
        if id != code.id() {
            return Err(OpenError::OtherKey);
        }
        let wrapped = Encrypted {
            nonce: read(&mut file, NONCE_LENGTH)?,
            value: read(&mut file, WRAPPED_KEY_LENGTH)?,
        };
        let key = decrypt(&code.key(), &key_context(id), &wrapped).map_err(|_| damaged())?;
        let mut reader = Self {
            file,
            key,
            number: 0,
            about: BackupAbout {
                site: String::new(),
                address: String::new(),
                started_at: time::OffsetDateTime::UNIX_EPOCH,
                wordpress_version: None,
                copied: SiteBackupInput::usual(BackupScope::Content),
            },
        };
        reader.about = from_json(&reader.expect(ABOUT)?)?;
        Ok(reader)
    }

    /// Gives every part to `each`, which can stop early with an error. If this
    /// succeeds, the whole file was there and unchanged.
    pub fn parts(
        mut self,
        mut each: impl FnMut(BackupPart, &mut dyn Read) -> io::Result<()>,
    ) -> io::Result<()> {
        loop {
            let (kind, data) = self.next()?;
            match kind {
                PART => {
                    let mut content = Counted {
                        from: GzDecoder::new(PartReader {
                            pieces: &mut self,
                            held: io::Cursor::default(),
                            end: None,
                        }),
                        bytes: 0,
                    };
                    each(from_json(&data)?, &mut content)?;
                    io::copy(&mut content, &mut io::sink())?;
                    let bytes = content.bytes;
                    let mut part = content.from.into_inner();
                    // Nothing may follow what the decoder read.
                    if part.read(&mut [0])? != 0 || part.end != Some(bytes) {
                        return Err(damaged());
                    }
                }
                END if self.file.read(&mut [0])? == 0 => return Ok(()),
                _ => return Err(damaged()),
            }
        }
    }

    fn expect(&mut self, wanted: u8) -> io::Result<Vec<u8>> {
        match self.next()? {
            (kind, data) if kind == wanted => Ok(data),
            _ => Err(damaged()),
        }
    }

    fn next(&mut self) -> io::Result<(u8, Vec<u8>)> {
        let mut length = [0; 4];
        self.file.read_exact(&mut length).map_err(cut_short)?;
        let length = u32::from_le_bytes(length) as usize;
        if length > LONGEST_PIECE {
            return Err(damaged());
        }
        let sealed = Encrypted {
            nonce: read(&mut self.file, NONCE_LENGTH)?,
            value: read(&mut self.file, length)?,
        };
        let open = |last| decrypt(&self.key, &piece_context(self.number, last), &sealed);
        let text = open(false).or_else(|_| open(true)).map_err(|_| damaged())?;
        self.number += 1;
        let (kind, data) = text.expose().split_first().ok_or_else(damaged)?;
        Ok((*kind, data.to_vec()))
    }
}

/// The compressed bytes of one part.
struct PartReader<'a> {
    pieces: &'a mut BackupReader,
    held: io::Cursor<Vec<u8>>,
    /// How long the part should be, once its end was reached.
    end: Option<u64>,
}

impl Read for PartReader<'_> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        loop {
            let count = self.held.read(into)?;
            if count > 0 || self.end.is_some() || into.is_empty() {
                return Ok(count);
            }
            match self.pieces.next()? {
                (DATA, data) => self.held = io::Cursor::new(data),
                (PART_END, data) => self.end = Some(from_json::<PartEnd>(&data)?.bytes),
                _ => return Err(damaged()),
            }
        }
    }
}

struct Counted<R> {
    from: R,
    bytes: u64,
}

impl<R: Read> Read for Counted<R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let count = self.from.read(into)?;
        self.bytes += count as u64;
        Ok(count)
    }
}

/// A file that was changed or cut short. The kind tells it from a disk error.
pub(crate) fn damaged() -> io::Error {
    ErrorKind::InvalidData.into()
}

fn cut_short(error: io::Error) -> io::Error {
    if error.kind() == ErrorKind::UnexpectedEof {
        damaged()
    } else {
        error
    }
}

fn read(from: &mut impl Read, length: usize) -> io::Result<Vec<u8>> {
    let mut bytes = vec![0; length];
    from.read_exact(&mut bytes).map_err(cut_short)?;
    Ok(bytes)
}

fn json(value: &impl Serialize) -> io::Result<Vec<u8>> {
    serde_json::to_vec(value).map_err(|_| damaged())
}

fn from_json<T: serde::de::DeserializeOwned>(text: &[u8]) -> io::Result<T> {
    serde_json::from_slice(text).map_err(|_| damaged())
}

fn key_context(id: KeyId) -> String {
    format!("wpkeep-backup-file-key-v1\n{}", u64::from_be_bytes(id))
}

/// Ties each piece to its place, and the last one to being the last.
fn piece_context(number: u64, last: bool) -> String {
    format!("wpkeep-backup-piece-v1\n{number}\n{last}")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn about() -> BackupAbout {
        BackupAbout {
            site: "Bakery".to_owned(),
            address: "https://bakery.example.com".to_owned(),
            started_at: time::OffsetDateTime::UNIX_EPOCH,
            wordpress_version: Some("7.0".to_owned()),
            copied: SiteBackupInput::usual(BackupScope::Content),
        }
    }

    pub fn write(path: &Path, code: &RecoveryCode, parts: &[(BackupPart, &[u8])]) -> u64 {
        let mut writer = BackupWriter::create(path, code, &about()).unwrap();
        for (part, data) in parts {
            writer.begin(part).unwrap();
            for piece in data.chunks(300_000) {
                writer.write(piece).unwrap();
            }
            writer.end().unwrap();
        }
        writer.finish().unwrap()
    }

    fn read_all(path: &Path, code: &RecoveryCode) -> io::Result<Vec<(BackupPart, Vec<u8>)>> {
        let reader = match BackupReader::open(path, code) {
            Ok(reader) => reader,
            Err(OpenError::Read(error)) => return Err(error),
            Err(_) => return Err(ErrorKind::Other.into()),
        };
        let mut found = Vec::new();
        reader.parts(|part, content| {
            let mut data = Vec::new();
            content.read_to_end(&mut data)?;
            found.push((part, data));
            Ok(())
        })?;
        Ok(found)
    }

    /// Doesn't get smaller, so that it fills several pieces.
    fn noise(length: usize) -> Vec<u8> {
        let mut state = 7_u32;
        std::iter::repeat_with(|| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        })
        .take(length)
        .collect()
    }

    fn files() -> BackupPart {
        BackupPart::Files {
            folder: "wp-content".to_owned(),
        }
    }

    #[test]
    fn what_was_written_can_be_read() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a");
        let code = RecoveryCode::random();
        let big = noise(3 * PIECE + 5);
        let parts = [
            (BackupPart::Database, &b"SECRET ROW"[..]),
            (files(), &big),
            (files(), b""),
        ];
        let size = write(&path, &code, &parts);
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(size, bytes.len() as u64);
        for hidden in ["SECRET", "Bakery", "wp-content"] {
            assert!(!bytes.windows(hidden.len()).any(|w| w == hidden.as_bytes()));
        }
        let expected: Vec<_> = parts.map(|(part, data)| (part, data.to_vec())).into();
        assert_eq!(read_all(&path, &code).unwrap(), expected);
        assert_eq!(BackupReader::open(&path, &code).unwrap().about, about());

        assert!(matches!(
            BackupReader::open(&path, &RecoveryCode::random()),
            Err(OpenError::OtherKey)
        ));
        assert!(BackupWriter::create(&path, &code, &about()).is_err());
    }

    #[test]
    fn a_file_that_is_not_whole_and_unchanged_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a");
        let code = RecoveryCode::random();
        write(&path, &code, &[(files(), &noise(2 * PIECE + 100))]);
        let whole = std::fs::read(&path).unwrap();
        let mut starts = Vec::new();
        let mut at = 8 + 8 + NONCE_LENGTH + WRAPPED_KEY_LENGTH;
        while at < whole.len() {
            starts.push(at);
            let length: [u8; 4] = whole[at..at + 4].try_into().unwrap();
            at += 4 + NONCE_LENGTH + u32::from_le_bytes(length) as usize;
        }
        // About, part, three of data, part end, end.
        assert_eq!(starts.len(), 7);

        let mut bad: Vec<Vec<u8>> = Vec::new();
        // Cut short, in a piece and between two.
        bad.push(whole[..whole.len() - 1].to_vec());
        bad.extend(starts.iter().map(|&start| whole[..start].to_vec()));
        // One changed byte, anywhere.
        for at in (16..whole.len())
            .step_by(whole.len() / 9)
            .chain(starts.clone())
        {
            let mut changed = whole.clone();
            changed[at] ^= 1;
            bad.push(changed);
        }
        // A piece less, a piece twice, and something after the end.
        bad.push([&whole[..starts[2]], &whole[starts[3]..]].concat());
        bad.push([&whole[..starts[3]], &whole[starts[2]..]].concat());
        bad.push([&whole[..], b"x"].concat());
        for (n, bytes) in bad.iter().enumerate() {
            std::fs::write(&path, bytes).unwrap();
            let error = read_all(&path, &code).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidData, "{n}");
        }
        std::fs::write(&path, b"PK").unwrap();
        assert!(matches!(
            BackupReader::open(&path, &code),
            Err(OpenError::NoBackup)
        ));
    }
}

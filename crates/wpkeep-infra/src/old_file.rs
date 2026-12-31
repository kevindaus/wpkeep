//! The file that holds what one change replaced or deleted. ADR 30 describes
//! the format.

use std::{
    fs::File,
    io::{self, BufReader, BufWriter, ErrorKind, Read, Write},
    path::Path,
};

use wpkeep_core::contracts::{OldEntry, SecretBytes};
use zeroize::Zeroize;

use crate::{
    database::keep_private,
    encryption::{Encrypted, decrypt, encrypt},
};

const MAGIC: &[u8; 8] = b"WPKEEPO1";
const NONCE_LENGTH: usize = 24;
const PIECE: usize = 256 * 1024;
/// A piece with its kind and its proof. The names of a link are shorter.
const LONGEST_PIECE: usize = PIECE + 64;

const ENTRY: u8 = 0;
const DATA: u8 = 1;
const END: u8 = 2;

pub(crate) struct OldFileWriter {
    file: BufWriter<File>,
    key: SecretBytes,
    /// Ties the file to its site and its change.
    context: String,
    written: u64,
    /// What isn't encrypted yet.
    waiting: Vec<u8>,
    pub entries: u32,
    pub size: u64,
}

impl OldFileWriter {
    pub fn create(path: &Path, key: SecretBytes, context: String) -> io::Result<Self> {
        let file = File::create_new(path)?;
        keep_private(path).map_err(|_| ErrorKind::PermissionDenied)?;
        let mut file = BufWriter::new(file);
        file.write_all(MAGIC)?;
        Ok(Self {
            file,
            key,
            context,
            written: 0,
            waiting: Vec::with_capacity(PIECE + 1),
            entries: 0,
            size: 0,
        })
    }

    pub fn begin(&mut self, entry: &OldEntry) -> io::Result<()> {
        self.flush()?;
        self.entries += 1;
        let entry = serde_json::to_vec(entry)?;
        self.piece(ENTRY, &entry)
    }

    pub fn write(&mut self, mut data: &[u8]) -> io::Result<()> {
        self.size += data.len() as u64;
        while !data.is_empty() {
            let now = data.len().min(PIECE - self.waiting.len());
            self.waiting.extend_from_slice(&data[..now]);
            data = &data[now..];
            if self.waiting.len() == PIECE {
                self.flush()?;
            }
        }
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<()> {
        self.flush()?;
        self.piece(END, &[])?;
        self.file.flush()?;
        self.file.get_ref().sync_all()
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.waiting.is_empty() {
            return Ok(());
        }
        let mut data = std::mem::take(&mut self.waiting);
        let written = self.piece(DATA, &data);
        data.zeroize();
        self.waiting = data;
        written
    }

    fn piece(&mut self, kind: u8, data: &[u8]) -> io::Result<()> {
        if data.len() > PIECE {
            return Err(ErrorKind::InvalidInput.into());
        }
        let plain = SecretBytes::new([&[kind], data].concat());
        let place = place(&self.context, self.written);
        let Encrypted { nonce, value } =
            encrypt(&self.key, &place, plain.expose()).map_err(|_| ErrorKind::InvalidData)?;
        self.written += 1;
        let length = u32::try_from(value.len()).map_err(|_| ErrorKind::InvalidInput)?;
        self.file.write_all(&length.to_le_bytes())?;
        self.file.write_all(&nonce)?;
        self.file.write_all(&value)
    }
}

impl Drop for OldFileWriter {
    fn drop(&mut self) {
        self.waiting.zeroize();
    }
}

pub(crate) enum Piece {
    Entry(OldEntry),
    Data(Vec<u8>),
    End,
}

pub(crate) struct OldFileReader {
    file: BufReader<File>,
    key: SecretBytes,
    context: String,
    read: u64,
}

impl OldFileReader {
    pub fn open(path: &Path, key: SecretBytes, context: String) -> io::Result<Self> {
        let mut file = BufReader::new(File::open(path)?);
        let mut magic = [0; MAGIC.len()];
        file.read_exact(&mut magic)?;
        if &magic != MAGIC {
            return Err(ErrorKind::InvalidData.into());
        }
        Ok(Self {
            file,
            key,
            context,
            read: 0,
        })
    }

    /// Fails if a piece was changed, moved or left out.
    pub fn next(&mut self) -> io::Result<Piece> {
        let mut length = [0; 4];
        self.file.read_exact(&mut length)?;
        let length = u32::from_le_bytes(length) as usize;
        if length > LONGEST_PIECE {
            return Err(ErrorKind::InvalidData.into());
        }
        let mut nonce = vec![0; NONCE_LENGTH];
        self.file.read_exact(&mut nonce)?;
        let mut value = vec![0; length];
        self.file.read_exact(&mut value)?;
        let place = place(&self.context, self.read);
        let plain = decrypt(&self.key, &place, &Encrypted { nonce, value })
            .map_err(|_| ErrorKind::InvalidData)?;
        self.read += 1;
        match plain.expose().split_first() {
            Some((&ENTRY, entry)) => Ok(Piece::Entry(serde_json::from_slice(entry)?)),
            Some((&DATA, data)) => Ok(Piece::Data(data.to_vec())),
            Some((&END, [])) => Ok(Piece::End),
            _ => Err(ErrorKind::InvalidData.into()),
        }
    }
}

fn place(context: &str, number: u64) -> String {
    format!("wpkeep-old-files-v1\n{context}\n{number}")
}

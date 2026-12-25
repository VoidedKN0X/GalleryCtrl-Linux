// SPDX-License-Identifier: GPL-3.0-only
//! A password-protected copy of the vault in one file, to keep somewhere else or to move to
//! another phone. Without it a lost or reset phone loses every photo in the vault, because the
//! vault key never leaves the keyring.
//!
//! ```text
//! header:  "GCVX" | version (1) = 1 | key derivation (1) = 1 | rounds (4, BE) | salt (16)
//! entry:   'E' | length (4, BE) | sealed details | length (4, BE) | sealed thumbnail (PNG, may be empty: length 0)
//!              | length (8, BE) | the photo or video as a vault file ([vaultformat], "GCV2")
//! end:     'Z' | length (4, BE) | sealed count
//! ```
//!
//! The export key is PBKDF2-HMAC-SHA256(password, salt, rounds), 32 bytes. "Sealed" is
//! [vaultformat::seal] with that key (12-byte nonce, AES-256-GCM, tag); the details are the JSON
//! `{"name","mime","date","size","width","height"}` and the count is `{"count":n}`. Each photo
//! or video is written in the vault's own file format with the export key in the place of the
//! vault key, so it is encrypted in 64 KB pieces and never held whole in memory. Nothing in the
//! file is readable without the password: no names, no dates, no thumbnails.
//!
//! A file that stops before its end record still gives back every entry that is whole.

use std::fs::File;
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

use rand::RngCore;
use serde::{Deserialize, Serialize};

use crate::media::vaultformat::{self, ChunkedReader, ChunkedWriter};

pub const MAGIC: &[u8; 4] = b"GCVX";
pub const VERSION: u8 = 1;
const KDF_PBKDF2_SHA256: u8 = 1;
pub const ROUNDS: u32 = if cfg!(test) { 1_000 } else { 600_000 };
const MAX_ROUNDS: u32 = 20_000_000;
/// The shortest password an export takes.
pub const PASSWORD_MIN: usize = 8;
const MAX_SMALL: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Details {
    pub name: String,
    pub mime: String,
    pub date: i64,
    pub size: u64,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
}

#[derive(Serialize, Deserialize)]
struct End {
    count: u64,
}

#[derive(Debug, PartialEq)]
pub enum ImportError {
    /// The vault itself can't be opened now.
    Shut,
    /// Not a GalleryCtrl vault export (or a newer kind this version can't read).
    NotAnExport,
    WrongPassword,
    Io(String),
}

#[derive(Debug, PartialEq, Default)]
pub struct Imported {
    pub added: usize,
    /// Already in the vault (same name, size and date): left alone.
    pub already: usize,
    /// Entries that were damaged and left out.
    pub damaged: usize,
    /// False when the file stopped before its end record or its count doesn't match.
    pub complete: bool,
}

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

fn derive(password: &str, salt: &[u8], rounds: u32) -> [u8; 32] {
    let mut k = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(password.as_bytes(), salt, rounds, &mut k);
    k
}

/// Writes an export. [next] hands over one entry at a time: its details, its thumbnail (PNG) and a
/// function that writes the plaintext; it returns None when there are no more.
pub struct Writer {
    out: BufWriter<File>,
    key: [u8; 32],
    count: u64,
}

impl Writer {
    pub fn create(path: &Path, password: &str) -> io::Result<Writer> {
        Self::create_with(path, password, ROUNDS)
    }

    fn create_with(path: &Path, password: &str, rounds: u32) -> io::Result<Writer> {
        let mut salt = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut salt);
        let mut out = BufWriter::new(File::create(path)?);
        out.write_all(MAGIC)?;
        out.write_all(&[VERSION, KDF_PBKDF2_SHA256])?;
        out.write_all(&rounds.to_be_bytes())?;
        out.write_all(&salt)?;
        Ok(Writer { out, key: derive(password, &salt, rounds), count: 0 })
    }

    fn small(&mut self, plain: &[u8]) -> io::Result<()> {
        if plain.is_empty() {
            return self.out.write_all(&0u32.to_be_bytes());
        }
        let s = vaultformat::seal(&self.key, plain);
        self.out.write_all(&(s.len() as u32).to_be_bytes())?;
        self.out.write_all(&s)
    }

    pub fn add(&mut self, details: &Details, thumbnail: &[u8], content: impl FnOnce(&mut dyn Write) -> io::Result<()>) -> io::Result<()> {
        self.out.write_all(b"E")?;
        self.small(&serde_json::to_vec(details).map_err(|_| bad("details"))?)?;
        self.small(if thumbnail.len() <= MAX_SMALL - 64 { thumbnail } else { &[] })?;
        // The length of the encrypted file is filled in once it is written.
        self.out.write_all(&0u64.to_be_bytes())?;
        self.out.flush()?;
        let start = self.out.get_ref().stream_position()?;
        let mut w = ChunkedWriter::new(&mut self.out, &self.key, vaultformat::CHUNK_LOG2)?;
        content(&mut w)?;
        w.finish()?;
        self.out.flush()?;
        let end = self.out.get_ref().stream_position()?;
        self.out.get_mut().seek(SeekFrom::Start(start - 8))?;
        self.out.get_mut().write_all(&(end - start).to_be_bytes())?;
        self.out.get_mut().seek(SeekFrom::Start(end))?;
        self.count += 1;
        Ok(())
    }

    /// The end record; the file is synced to the disk.
    pub fn finish(mut self) -> io::Result<u64> {
        self.out.write_all(b"Z")?;
        let end = serde_json::to_vec(&End { count: self.count }).map_err(|_| bad("count"))?;
        self.small(&end)?;
        let f = self.out.into_inner().map_err(|e| e.into_error())?;
        f.sync_all()?;
        self.key.fill(0);
        Ok(self.count)
    }
}

/// Reads an export, entry by entry.
pub struct Reader {
    file: File,
    key: [u8; 32],
    len: u64,
    first: bool,
}

/// One entry: its details and thumbnail, and where its encrypted file sits in the export.
pub struct Entry {
    pub details: Details,
    pub thumbnail: Vec<u8>,
    start: u64,
    length: u64,
}

pub enum Next {
    Entry(Entry),
    /// The end record, with the number of entries the export was written with.
    End(u64),
    /// The file stops here without an end record.
    CutOff,
}

impl Reader {
    pub fn open(path: &Path, password: &str) -> Result<Reader, ImportError> {
        let mut file = File::open(path).map_err(|e| ImportError::Io(e.to_string()))?;
        let len = file.metadata().map_err(|e| ImportError::Io(e.to_string()))?.len();
        let mut h = [0u8; 26];
        file.read_exact(&mut h).map_err(|_| ImportError::NotAnExport)?;
        if &h[..4] != MAGIC || h[4] != VERSION || h[5] != KDF_PBKDF2_SHA256 {
            return Err(ImportError::NotAnExport);
        }
        let rounds = u32::from_be_bytes([h[6], h[7], h[8], h[9]]);
        let least = if cfg!(test) { 1 } else { 100_000 };
        if !(least..=MAX_ROUNDS).contains(&rounds) {
            return Err(ImportError::NotAnExport);
        }
        Ok(Reader { file, key: derive(password, &h[10..26], rounds), len, first: true })
    }

    fn small(&mut self) -> io::Result<Option<Vec<u8>>> {
        let mut l = [0u8; 4];
        self.file.read_exact(&mut l)?;
        let n = u32::from_be_bytes(l) as usize;
        if n == 0 {
            return Ok(Some(vec![]));
        }
        if n > MAX_SMALL {
            return Err(bad("too large"));
        }
        let mut b = vec![0u8; n];
        self.file.read_exact(&mut b)?;
        Ok(vaultformat::open_sealed(&self.key, &b))
    }

    /// The next record. A password that doesn't open the first record is a wrong password.
    pub fn next(&mut self) -> Result<Next, ImportError> {
        let first = std::mem::replace(&mut self.first, false);
        let mut kind = [0u8; 1];
        if self.file.read_exact(&mut kind).is_err() {
            return Ok(Next::CutOff);
        }
        let opened = |r: io::Result<Option<Vec<u8>>>| -> Result<Option<Vec<u8>>, ImportError> {
            match r {
                Ok(Some(v)) => Ok(Some(v)),
                Ok(None) if first => Err(ImportError::WrongPassword),
                Ok(None) => Err(ImportError::Io("damaged".into())),
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(None),
                Err(e) => Err(ImportError::Io(e.to_string())),
            }
        };
        match kind[0] {
            b'Z' => {
                let Some(b) = opened(self.small())? else { return Ok(Next::CutOff) };
                let end: End = serde_json::from_slice(&b).map_err(|_| ImportError::Io("damaged".into()))?;
                Ok(Next::End(end.count))
            }
            b'E' => {
                let Some(d) = opened(self.small())? else { return Ok(Next::CutOff) };
                let details: Details = serde_json::from_slice(&d).map_err(|_| ImportError::Io("damaged".into()))?;
                let Some(thumbnail) = opened(self.small())? else { return Ok(Next::CutOff) };
                let mut l = [0u8; 8];
                if self.file.read_exact(&mut l).is_err() {
                    return Ok(Next::CutOff);
                }
                let length = u64::from_be_bytes(l);
                let start = self.file.stream_position().map_err(|e| ImportError::Io(e.to_string()))?;
                if length == 0 || start.checked_add(length).is_none_or(|e| e > self.len) {
                    return Ok(Next::CutOff);
                }
                self.file.seek(SeekFrom::Start(start + length)).map_err(|e| ImportError::Io(e.to_string()))?;
                Ok(Next::Entry(Entry { details, thumbnail, start, length }))
            }
            _ => Err(ImportError::Io("damaged".into())),
        }
    }

    /// Copies [e]'s plaintext to [out] piece by piece. The encrypted file is first copied, still
    /// encrypted, to [scratch] (removed afterwards), so every piece is checked before it is used.
    pub fn copy_entry(&mut self, e: &Entry, scratch: &Path, out: &mut dyn Write) -> io::Result<()> {
        let back = self.file.stream_position()?;
        let r = (|| {
            self.file.seek(SeekFrom::Start(e.start))?;
            let mut f = File::create(scratch)?;
            let copied = io::copy(&mut (&mut self.file).take(e.length), &mut f)?;
            if copied != e.length {
                return Err(bad("cut off"));
            }
            drop(f);
            let mut r = ChunkedReader::open(scratch, &self.key)?;
            if r.size != e.details.size {
                return Err(bad("size differs"));
            }
            r.copy_to(out).map(|_| ())
        })();
        let _ = std::fs::remove_file(scratch);
        self.file.seek(SeekFrom::Start(back))?;
        r
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.key.fill(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("galleryctrl-export-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn details(name: &str, size: usize) -> Details {
        Details { name: name.into(), mime: "image/jpeg".into(), date: 1_766_000_000_000, size: size as u64, width: 4, height: 3 }
    }

    fn sample(dir: &Path, contents: &[Vec<u8>]) -> std::path::PathBuf {
        let p = dir.join("vault.gcvault");
        let mut w = Writer::create_with(&p, "correct horse", 3).unwrap();
        for (i, c) in contents.iter().enumerate() {
            w.add(&details(&format!("photo-{i}.jpg"), c.len()), b"thumb", |o| o.write_all(c)).unwrap();
        }
        assert_eq!(w.finish().unwrap(), contents.len() as u64);
        p
    }

    fn read_all(p: &Path, password: &str) -> Result<(Vec<(Details, Vec<u8>, Vec<u8>)>, Option<u64>), ImportError> {
        let mut r = Reader::open(p, password)?;
        let mut out = vec![];
        loop {
            match r.next()? {
                Next::Entry(e) => {
                    let mut b = vec![];
                    r.copy_entry(&e, &p.with_extension("scratch"), &mut b).map_err(|x| ImportError::Io(x.to_string()))?;
                    out.push((e.details.clone(), e.thumbnail.clone(), b));
                }
                Next::End(n) => return Ok((out, Some(n))),
                Next::CutOff => return Ok((out, None)),
            }
        }
    }

    #[test]
    fn what_goes_in_comes_out() {
        let d = tmp("round");
        // Empty, small, exactly one piece, and several pieces with a rest.
        let contents = vec![vec![], b"hello".to_vec(), vec![7u8; 65536], (0..200_000u32).map(|i| (i % 251) as u8).collect::<Vec<u8>>()];
        let p = sample(&d, &contents);
        let (got, end) = read_all(&p, "correct horse").unwrap();
        assert_eq!(end, Some(4));
        assert_eq!(got.len(), 4);
        for (i, (det, thumb, body)) in got.iter().enumerate() {
            assert_eq!(det, &details(&format!("photo-{i}.jpg"), contents[i].len()));
            assert_eq!(thumb, b"thumb");
            assert_eq!(body, &contents[i]);
        }
        assert!(!d.join("vault.scratch").exists(), "the scratch copy is removed");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn nothing_is_readable_without_the_password() {
        let d = tmp("plain");
        let p = sample(&d, &[b"SECRET-CONTENT-SECRET-CONTENT".to_vec()]);
        let raw = std::fs::read(&p).unwrap();
        for needle in [&b"SECRET-CONTENT"[..], b"photo-0", b"image/jpeg", b"thumb"] {
            assert!(!raw.windows(needle.len()).any(|w| w == needle));
        }
        assert_eq!(read_all(&p, "wrong horse").err(), Some(ImportError::WrongPassword));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn other_files_are_refused() {
        let d = tmp("other");
        let p = d.join("x.gcvault");
        std::fs::write(&p, b"not an export at all, just some text").unwrap();
        assert!(matches!(Reader::open(&p, "pw"), Err(ImportError::NotAnExport)));
        std::fs::write(&p, b"GCV").unwrap();
        assert!(matches!(Reader::open(&p, "pw"), Err(ImportError::NotAnExport)));
        // A newer version.
        let mut raw = std::fs::read(sample(&d, &[b"a".to_vec()])).unwrap();
        raw[4] = 2;
        std::fs::write(&p, &raw).unwrap();
        assert!(matches!(Reader::open(&p, "correct horse"), Err(ImportError::NotAnExport)));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_cut_off_file_gives_back_what_is_whole() {
        let d = tmp("cut");
        let contents = vec![b"first".to_vec(), vec![9u8; 100_000], b"third".to_vec()];
        let p = sample(&d, &contents);
        let raw = std::fs::read(&p).unwrap();
        // Without the end record.
        let cut = d.join("cut.gcvault");
        std::fs::write(&cut, &raw[..raw.len() - 20]).unwrap();
        let (got, end) = read_all(&cut, "correct horse").unwrap();
        assert_eq!((got.len(), end), (3, None));
        // In the middle of the second entry.
        std::fs::write(&cut, &raw[..raw.len() / 2]).unwrap();
        let (got, end) = read_all(&cut, "correct horse").unwrap();
        assert_eq!((got.len(), end), (1, None));
        assert_eq!(got[0].2, b"first");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_changed_byte_is_noticed() {
        let d = tmp("flip");
        let p = sample(&d, &[vec![1u8; 70_000]]);
        let mut raw = std::fs::read(&p).unwrap();
        let n = raw.len();
        raw[n / 2] ^= 1;
        std::fs::write(&p, &raw).unwrap();
        let mut r = Reader::open(&p, "correct horse").unwrap();
        let Next::Entry(e) = r.next().unwrap() else { panic!("entry") };
        let mut out = vec![];
        assert!(r.copy_entry(&e, &d.join("s"), &mut out).is_err());
        let _ = std::fs::remove_dir_all(d);
    }
}

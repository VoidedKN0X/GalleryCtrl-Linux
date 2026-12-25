// SPDX-License-Identifier: GPL-3.0-only
//! The vault's file format, version 2, byte for byte as on Android (VaultFormat.kt): every file has
//! its own random AES-256 key, wrapped by the vault key, and the content is encrypted in 64 KB
//! pieces, each with its own AES-GCM tag. So a file can be read from any position (videos play and
//! seek) and copied out piece by piece, without ever holding the whole file in memory.
//!
//! ```text
//! header: "GCV2" | version (1) | log2(chunk size) (1) | wrapped key length (2, BE) | wrapped key | nonce prefix (7)
//! body:   chunk 0 | chunk 1 | ... | last chunk      each chunk = AES-GCM(up to chunk size bytes) + 16-byte tag
//! ```
//!
//! The nonce of chunk `i` is the file's random 7-byte prefix, `i` (4 bytes, BE) and one byte that is
//! 1 only for the last chunk (Tink's streaming AEAD). The whole header is the associated data of
//! every chunk: chunks can't be swapped, repeated or moved, a file cut off at a chunk boundary
//! fails, and anything changed fails its chunk's tag. Even an empty file has one (empty) last chunk.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use aes_gcm::aead::{AeadInOut, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce, Tag};
use rand::RngCore;
use sha2::Digest;

pub const MAGIC: &[u8; 4] = b"GCV2";
pub const VERSION: u8 = 2;
pub const CHUNK_LOG2: u8 = 16;
pub const TAG: usize = 16;
const PREFIX: usize = 7;

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

/// A file that ends too soon is damaged ([io::ErrorKind::InvalidData]); one that can't be read now isn't.
fn cut_off(e: io::Error) -> io::Error {
    if e.kind() == io::ErrorKind::UnexpectedEof { bad("cut off") } else { e }
}

/// Wraps and unwraps a file's own key with the vault key: [iv length][iv][AES-GCM(key) + tag], as
/// Android's Keystore wrapper writes it.
pub fn wrap(master: &[u8; 32], key: &[u8]) -> Vec<u8> {
    let c = Aes256Gcm::new_from_slice(master).expect("key");
    let mut iv = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut iv);
    let mut buf = key.to_vec();
    let tag = c.encrypt_inout_detached(&Nonce::try_from(&iv[..]).unwrap(), &[], buf.as_mut_slice().into()).expect("encrypt");
    let mut out = vec![12u8];
    out.extend_from_slice(&iv);
    out.extend(buf);
    out.extend_from_slice(&tag);
    out
}

pub fn unwrap(master: &[u8; 32], w: &[u8]) -> io::Result<Vec<u8>> {
    let n = *w.first().ok_or_else(|| bad("bad wrapped key"))? as usize;
    if !(12..=16).contains(&n) || w.len() <= 1 + n + TAG || n != 12 {
        return Err(bad("bad wrapped key"));
    }
    let c = Aes256Gcm::new_from_slice(master).map_err(|_| bad("key"))?;
    let body = &w[1 + n..];
    let (ct, tag) = body.split_at(body.len() - TAG);
    let mut buf = ct.to_vec();
    c.decrypt_inout_detached(&Nonce::try_from(&w[1..1 + n]).unwrap(), &[], buf.as_mut_slice().into(), &Tag::try_from(tag).unwrap()).map_err(|_| bad("the key can't be unwrapped"))?;
    Ok(buf)
}

/// One-shot sealing for small things (the index): [12-byte iv][ciphertext + tag].
pub fn seal(master: &[u8; 32], plain: &[u8]) -> Vec<u8> {
    let c = Aes256Gcm::new_from_slice(master).expect("key");
    let mut iv = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut iv);
    let mut buf = plain.to_vec();
    let tag = c.encrypt_inout_detached(&Nonce::try_from(&iv[..]).unwrap(), &[], buf.as_mut_slice().into()).expect("encrypt");
    let mut out = iv.to_vec();
    out.extend(buf);
    out.extend_from_slice(&tag);
    out
}

pub fn open_sealed(master: &[u8; 32], data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 12 + TAG {
        return None;
    }
    let c = Aes256Gcm::new_from_slice(master).ok()?;
    let (ct, tag) = data[12..].split_at(data.len() - 12 - TAG);
    let mut buf = ct.to_vec();
    c.decrypt_inout_detached(&Nonce::try_from(&data[..12]).ok()?, &[], buf.as_mut_slice().into(), &Tag::try_from(tag).ok()?).ok()?;
    Some(buf)
}

fn nonce(prefix: &[u8], index: u64, last: bool) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[..PREFIX].copy_from_slice(prefix);
    n[7..11].copy_from_slice(&(index as u32).to_be_bytes());
    n[11] = last as u8;
    n
}

fn header(wrapped: &[u8], prefix: &[u8], log2: u8) -> Vec<u8> {
    let mut h = MAGIC.to_vec();
    h.push(VERSION);
    h.push(log2);
    h.extend((wrapped.len() as u16).to_be_bytes());
    h.extend_from_slice(wrapped);
    h.extend_from_slice(prefix);
    h
}

/// Writes the format to [out]: the header straight away, then one sealed chunk for every chunk
/// size of data; the last chunk is sealed by [ChunkedWriter::finish].
pub struct ChunkedWriter<W: Write> {
    out: W,
    cipher: Aes256Gcm,
    header: Vec<u8>,
    prefix: [u8; PREFIX],
    buf: Vec<u8>,
    chunk: usize,
    index: u64,
}

impl<W: Write> ChunkedWriter<W> {
    pub fn new(mut out: W, master: &[u8; 32], log2: u8) -> io::Result<Self> {
        let mut key = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut key);
        let mut prefix = [0u8; PREFIX];
        rand::thread_rng().fill_bytes(&mut prefix);
        let header = header(&wrap(master, &key), &prefix, log2);
        out.write_all(&header)?;
        let cipher = Aes256Gcm::new_from_slice(&key).expect("key");
        key.fill(0);
        let chunk = 1usize << log2;
        Ok(ChunkedWriter { out, cipher, header, prefix, buf: Vec::with_capacity(chunk), chunk, index: 0 })
    }
    fn seal(&mut self, last: bool) -> io::Result<()> {
        if self.index > 0xFFFF_FFFF {
            return Err(bad("file too large"));
        }
        let n = nonce(&self.prefix, self.index, last);
        let tag = self.cipher.encrypt_inout_detached(&Nonce::try_from(&n[..]).unwrap(), &self.header, self.buf.as_mut_slice().into()).map_err(|_| bad("encrypt"))?;
        self.out.write_all(&self.buf)?;
        self.out.write_all(&tag)?;
        self.buf.clear();
        self.index += 1;
        Ok(())
    }
    pub fn finish(mut self) -> io::Result<W> {
        self.seal(true)?;
        self.out.flush()?;
        Ok(self.out)
    }
}

impl<W: Write> Write for ChunkedWriter<W> {
    fn write(&mut self, mut b: &[u8]) -> io::Result<usize> {
        let total = b.len();
        while !b.is_empty() {
            // A full chunk goes out only once more data follows: the last one is sealed differently.
            if self.buf.len() == self.chunk {
                self.seal(false)?;
            }
            let n = b.len().min(self.chunk - self.buf.len());
            self.buf.extend_from_slice(&b[..n]);
            b = &b[n..];
        }
        Ok(total)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Encrypts everything [write] produces into [path] (a temporary file first, synced, then renamed).
pub fn write_file(path: &Path, master: &[u8; 32], write: impl FnOnce(&mut dyn Write) -> io::Result<()>) -> io::Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", path.extension().and_then(|e| e.to_str()).unwrap_or("")));
    let r = (|| {
        let f = File::create(&tmp)?;
        let mut w = ChunkedWriter::new(io::BufWriter::new(f), master, CHUNK_LOG2)?;
        write(&mut w)?;
        let f = w.finish()?.into_inner().map_err(|e| e.into_error())?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// Reads a version-2 file: its plaintext size, any range of it, or all of it. One chunk is
/// decrypted (and kept) at a time; every chunk's tag is checked before any of its bytes are used.
pub struct ChunkedReader {
    file: File,
    cipher: Aes256Gcm,
    header: Vec<u8>,
    prefix: Vec<u8>,
    chunk: usize,
    chunks: u64,
    last_plain: usize,
    pub size: u64,
    cached: Option<(u64, Vec<u8>)>,
}

impl ChunkedReader {
    pub fn open(path: &Path, master: &[u8; 32]) -> io::Result<Self> {
        let mut file = File::open(path)?;
        let mut fixed = [0u8; 8];
        file.read_exact(&mut fixed).map_err(cut_off)?;
        if &fixed[..4] != MAGIC || fixed[4] != VERSION {
            return Err(bad("not a vault file"));
        }
        let log2 = fixed[5];
        if !(8..=24).contains(&log2) {
            return Err(bad("bad chunk size"));
        }
        let wl = u16::from_be_bytes([fixed[6], fixed[7]]) as usize;
        if !(1..=1024).contains(&wl) {
            return Err(bad("bad key length"));
        }
        let mut wrapped = vec![0u8; wl];
        file.read_exact(&mut wrapped).map_err(cut_off)?;
        let mut prefix = vec![0u8; PREFIX];
        file.read_exact(&mut prefix).map_err(cut_off)?;
        let header = header(&wrapped, &prefix, log2);
        let chunk = 1usize << log2;
        let body = file.metadata()?.len().saturating_sub(header.len() as u64);
        let full = (chunk + TAG) as u64;
        let (whole, rest) = (body / full, body % full);
        let (chunks, last_plain) = if body < TAG as u64 {
            return Err(bad("cut off"));
        } else if rest == 0 {
            (whole, chunk)
        } else if rest < TAG as u64 {
            return Err(bad("cut off"));
        } else {
            (whole + 1, (rest - TAG as u64) as usize)
        };
        let mut key = unwrap(master, &wrapped)?;
        if key.len() != 32 {
            return Err(bad("bad key"));
        }
        let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| bad("bad key"))?;
        key.fill(0);
        let size = (chunks - 1) * chunk as u64 + last_plain as u64;
        Ok(ChunkedReader { file, cipher, header, prefix, chunk, chunks, last_plain, size, cached: None })
    }

    fn load(&mut self, index: u64) -> io::Result<()> {
        if self.cached.as_ref().is_some_and(|(i, _)| *i == index) {
            return Ok(());
        }
        let last = index == self.chunks - 1;
        let plain = if last { self.last_plain } else { self.chunk };
        let mut sealed = vec![0u8; plain + TAG];
        self.file.seek(SeekFrom::Start(self.header.len() as u64 + index * (self.chunk + TAG) as u64))?;
        self.file.read_exact(&mut sealed).map_err(cut_off)?;
        let tag = sealed.split_off(plain);
        let n = nonce(&self.prefix, index, last);
        self.cipher
            .decrypt_inout_detached(&Nonce::try_from(&n[..]).unwrap(), &self.header, sealed.as_mut_slice().into(), &Tag::try_from(&tag[..]).unwrap())
            .map_err(|_| bad("a piece doesn't check out"))?;
        self.cached = Some((index, sealed));
        Ok(())
    }

    /// Up to `dst.len()` plaintext bytes from [pos]; 0 at or past the end.
    pub fn read_at(&mut self, pos: u64, dst: &mut [u8]) -> io::Result<usize> {
        if pos >= self.size || dst.is_empty() {
            return Ok(0);
        }
        let mut p = pos;
        let total = dst.len().min((self.size - pos) as usize);
        let mut o = 0;
        while o < total {
            let index = p / self.chunk as u64;
            self.load(index)?;
            let within = (p - index * self.chunk as u64) as usize;
            let data = &self.cached.as_ref().unwrap().1;
            let n = (total - o).min(data.len() - within);
            dst[o..o + n].copy_from_slice(&data[within..within + n]);
            o += n;
            p += n as u64;
        }
        Ok(total)
    }

    /// All of the plaintext (small files: thumbnails, photos that fit in memory).
    pub fn read_all(&mut self) -> io::Result<Vec<u8>> {
        let mut out = vec![0u8; self.size as usize];
        let n = self.read_at(0, &mut out)?;
        if n as u64 != self.size {
            return Err(bad("cut off"));
        }
        if self.size == 0 {
            self.load(0)?;
        }
        Ok(out)
    }

    /// Copies all of the plaintext to [out], piece by piece; returns its SHA-256.
    pub fn copy_to(&mut self, out: &mut dyn Write) -> io::Result<[u8; 32]> {
        let mut md = sha2::Sha256::new();
        let mut buf = vec![0u8; self.chunk];
        let mut p = 0;
        loop {
            let n = self.read_at(p, &mut buf)?;
            if n == 0 {
                break;
            }
            md.update(&buf[..n]);
            out.write_all(&buf[..n])?;
            p += n as u64;
        }
        if self.size == 0 {
            self.load(0)?;
        }
        Ok(md.finalize().into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("gcv-test-{}-{}", std::process::id(), rand::random::<u32>()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn round_trip_random_access_and_tamper() {
        let d = dir();
        let master = [3u8; 32];
        for len in [0usize, 1, 65536, 65537, 200_000] {
            let data: Vec<u8> = (0..len).map(|i| (i * 7 % 251) as u8).collect();
            let p = d.join(format!("{len}.gcv"));
            write_file(&p, &master, |w| w.write_all(&data)).unwrap();
            let mut r = ChunkedReader::open(&p, &master).unwrap();
            assert_eq!(r.size, len as u64);
            assert_eq!(r.read_all().unwrap(), data);
            if len > 70_000 {
                let mut b = vec![0u8; 1000];
                assert_eq!(r.read_at(65_000, &mut b).unwrap(), 1000);
                assert_eq!(&b[..], &data[65_000..66_000]);
                // A changed byte fails its chunk.
                let mut raw = std::fs::read(&p).unwrap();
                let n = raw.len();
                raw[n - 40] ^= 1;
                std::fs::write(&p, &raw).unwrap();
                assert!(ChunkedReader::open(&p, &master).unwrap().read_all().is_err());
                // Cut off at a chunk boundary: the new last chunk wasn't sealed as the last one.
                let mut raw = std::fs::read(&p).unwrap();
                raw.truncate(raw.len() - (raw.len() - 8 - 61 - 7 - 2) % (65536 + 16));
                std::fs::write(&p, &raw).unwrap();
                assert!(ChunkedReader::open(&p, &master).and_then(|mut r| r.read_all()).is_err());
            }
            assert!(ChunkedReader::open(&d.join(format!("{len}.gcv")), &[4u8; 32]).is_err() || len > 70_000);
        }
        let s = seal(&master, b"index");
        assert_eq!(open_sealed(&master, &s).unwrap(), b"index");
        assert!(open_sealed(&[1u8; 32], &s).is_none());
        std::fs::remove_dir_all(d).ok();
    }
}

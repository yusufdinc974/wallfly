//! What Wallfly remembers between runs: one line of facts per photo, plus the
//! thumbnails in an append-only file. Photos themselves are never touched.
//!
//! Thumbnails are written before the line that points at them, so a crash or a
//! full disk can lose the newest entries but never leave a wrong one.
use crate::decode::TINY_BYTES;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Record {
    /// File path, size and modified time: if any changes, the photo is read again.
    pub p: PathBuf,
    pub s: u64,
    pub m: i64,
    /// Width and height, upright.
    pub d: (u32, u32),
    /// Date taken, if the photo or its name says so.
    pub t: Option<i64>,
    pub g: Option<(f64, f64)>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub c: String,
    /// Main colour: lightness, strength, hue.
    pub k: [f32; 3],
    /// Where the thumbnails sit in the pack: start, then the length of each.
    pub o: (u64, u32, u32),
    /// Which entry in the file of tiny thumbnails.
    #[serde(default)]
    pub n: u32,
    /// Set when the file could not be read, so it is not tried on every start.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub x: bool,
}

/// Bump when thumbnails or records change shape.
const VERSION: u32 = 1;

pub struct Cache {
    index: File,
    pack: File,
    tiny: File,
    pub dir: PathBuf,
    _lock: File,
}

impl Cache {
    /// Opens the cache in `dir`. If another Wallfly is using it, falls back to
    /// a private folder that this run fills by itself.
    pub fn open(dir: &Path) -> std::io::Result<(Self, HashMap<PathBuf, Record>)> {
        std::fs::create_dir_all(dir)?;
        let lock = OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("lock"))?;
        if lock.try_lock().is_err() {
            return Self::open(&dir.join(format!("second-{}", std::process::id())));
        }
        // Leftovers of second windows that have since closed.
        for e in std::fs::read_dir(dir)?.flatten() {
            if e.file_name().to_string_lossy().starts_with("second-") && File::open(e.path().join("lock")).is_ok_and(|f| f.try_lock().is_ok()) {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
        let open = |n: &str| OpenOptions::new().create(true).read(true).append(true).open(dir.join(format!("{n}-v{VERSION}")));
        let (mut index, pack, tiny) = (open("index")?, open("thumbs")?, open("tiny")?);
        let (end, slots) = (pack.metadata()?.len(), tiny.metadata()?.len() / TINY_BYTES as u64);
        let mut found = HashMap::new();
        let mut torn = false;
        let mut r = BufReader::with_capacity(1 << 20, &index);
        let mut line = Vec::new();
        while r.read_until(b'\n', &mut line)? > 0 {
            torn = line.last() != Some(&b'\n');
            if let Ok(rec) = serde_json::from_slice::<Record>(&line)
                && (rec.x || (rec.o.0 + u64::from(rec.o.1) + u64::from(rec.o.2) <= end && u64::from(rec.n) < slots))
            {
                found.insert(rec.p.clone(), rec);
            }
            line.clear();
        }
        if torn {
            index.write_all(b"\n")?;
        }
        Ok((Self { index, pack, tiny, dir: dir.to_path_buf(), _lock: lock }, found))
    }

    pub fn pack_path(&self) -> PathBuf {
        self.dir.join(format!("thumbs-v{VERSION}"))
    }

    pub fn tiny_path(&self) -> PathBuf {
        self.dir.join(format!("tiny-v{VERSION}"))
    }

    pub fn add(&mut self, rec: &mut Record, tiny: &[u8], small: &[u8], large: &[u8]) -> std::io::Result<()> {
        if !rec.x {
            // Always ask for the end: a failed write may have left part of itself behind.
            let at = self.tiny.seek(SeekFrom::End(0))?;
            let slot = at.div_ceil(TINY_BYTES as u64);
            // Not `set_len`: Windows refuses that on a file opened for appending.
            self.tiny.write_all(&vec![0; (slot * TINY_BYTES as u64 - at) as usize])?;
            self.tiny.write_all(tiny)?;
            let start = self.pack.seek(SeekFrom::End(0))?;
            self.pack.write_all(&[small, large].concat())?;
            rec.o = (start, small.len() as u32, large.len() as u32);
            rec.n = slot as u32;
        }
        let mut line = serde_json::to_vec(rec)?;
        line.push(b'\n');
        self.index.write_all(&line)
    }
}

/// Reads thumbnails back. Each thread that streams them holds its own.
pub struct PackReader(File);

impl PackReader {
    pub fn open(path: &Path) -> std::io::Result<Self> {
        File::open(path).map(Self)
    }

    fn at(&mut self, start: u64, len: usize) -> std::io::Result<Vec<u8>> {
        self.0.seek(SeekFrom::Start(start))?;
        let mut v = vec![0; len];
        self.0.read_exact(&mut v)?;
        Ok(v)
    }

    pub fn small(&mut self, o: (u64, u32, u32)) -> std::io::Result<Vec<u8>> {
        self.at(o.0, o.1 as usize)
    }

    pub fn large(&mut self, o: (u64, u32, u32)) -> std::io::Result<Vec<u8>> {
        self.at(o.0 + u64::from(o.1), o.2 as usize)
    }
}

/// Every tiny thumbnail at once: `slot * TINY_BYTES` is where each one starts.
pub fn read_tinies(path: &Path) -> std::io::Result<Vec<u8>> {
    std::fs::read(path)
}

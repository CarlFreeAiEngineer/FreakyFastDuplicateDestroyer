//! Reads the chosen folders on all processor cores. The per-folder reader is
//! the platform's fastest bulk call (from FreakyFastFileFinder).

use crate::filter::Filter;
use rayon::Scope;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(target_os = "linux")]
use crate::linux as plat;
#[cfg(target_os = "macos")]
use crate::mac as plat;
#[cfg(windows)]
use crate::windows as plat;

/// What one folder holds: the wanted files, and the folders inside it.
pub struct Listing<'a> {
    filter: &'a Filter,
    /// File names end to end; `files` holds (end of name, size).
    names: Vec<u8>,
    files: Vec<(u32, u64)>,
    dirs: Vec<Vec<u8>>,
}

impl Listing<'_> {
    pub fn wants(&self, name: &[u8]) -> bool {
        self.filter.name(name) && !crate::skip::file(name)
    }

    pub fn file(&mut self, name: &[u8], size: u64) {
        if self.filter.size(size) && self.wants(name) {
            self.names.extend_from_slice(name);
            self.files.push((self.names.len() as u32, size));
        }
    }

    pub fn dir(&mut self, name: &[u8]) {
        self.dirs.push(name.to_vec());
    }
}

struct Batch {
    dir: Vec<u8>,
    names: Vec<u8>,
    files: Vec<(u32, u64)>,
}

#[derive(Default)]
pub struct Walked {
    batches: Vec<Batch>,
    pub files: usize,
    /// Folders that could not be read (no permission, usually).
    pub unreadable: u64,
    /// Folders left out by the rules in `skip`.
    pub skipped: u64,
}

struct Ctx<'a> {
    filter: &'a Filter,
    everything: bool,
    out: Mutex<Vec<Batch>>,
    unreadable: AtomicU64,
    skipped: AtomicU64,
}

const SEP: u8 = std::path::MAIN_SEPARATOR as u8;

fn join(dir: &[u8], name: &[u8]) -> Vec<u8> {
    let mut p = Vec::with_capacity(dir.len() + 1 + name.len());
    p.extend_from_slice(dir);
    if p.last() != Some(&SEP) {
        p.push(SEP);
    }
    p.extend_from_slice(name);
    p
}

pub fn to_path(bytes: Vec<u8>) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        PathBuf::from(std::ffi::OsString::from_vec(bytes))
    }
    #[cfg(not(unix))]
    {
        PathBuf::from(String::from_utf8_lossy(&bytes).into_owned())
    }
}

fn to_bytes(p: &Path) -> Vec<u8> {
    p.as_os_str().as_encoded_bytes().to_vec()
}

fn walk_dir<'s>(s: &Scope<'s>, ctx: &'s Ctx<'s>, dir: Vec<u8>) {
    let mut l = Listing { filter: ctx.filter, names: Vec::new(), files: Vec::new(), dirs: Vec::new() };
    if plat::list_dir(&dir, &mut l).is_err() {
        ctx.unreadable.fetch_add(1, Ordering::Relaxed);
    }
    for name in &l.dirs {
        let child = join(&dir, name);
        if crate::skip::trash(name) || (!ctx.everything && crate::skip::folder(&child, name)) {
            ctx.skipped.fetch_add(1, Ordering::Relaxed);
            continue;
        }
        s.spawn(move |s| walk_dir(s, ctx, child));
    }
    if !l.files.is_empty() {
        ctx.out.lock().unwrap().push(Batch { dir, names: l.names, files: l.files });
    }
}

pub fn walk(roots: &[PathBuf], filter: &Filter, everything: bool) -> Walked {
    let ctx = Ctx {
        filter,
        everything,
        out: Mutex::new(Vec::new()),
        unreadable: AtomicU64::new(0),
        skipped: AtomicU64::new(0),
    };
    rayon::scope(|s| {
        for r in roots {
            let ctx = &ctx;
            s.spawn(move |s| walk_dir(s, ctx, to_bytes(r)));
        }
    });
    let batches = ctx.out.into_inner().unwrap();
    Walked {
        files: batches.iter().map(|b| b.files.len()).sum(),
        batches,
        unreadable: ctx.unreadable.into_inner(),
        skipped: ctx.skipped.into_inner(),
    }
}

impl Walked {
    /// Paths of all files whose size at least one other file shares. Full
    /// paths are built only for these, usually a small part of the whole.
    pub fn same_size(&self) -> Vec<PathBuf> {
        let mut all: Vec<(u64, u32, u32)> = Vec::with_capacity(self.files);
        for (b, batch) in self.batches.iter().enumerate() {
            all.extend(batch.files.iter().enumerate().map(|(f, &(_, size))| (size, b as u32, f as u32)));
        }
        use rayon::slice::ParallelSliceMut;
        all.par_sort_unstable();
        let mut out = Vec::new();
        for group in all.chunk_by(|a, b| a.0 == b.0).filter(|g| g.len() > 1) {
            for &(_, b, f) in group {
                let batch = &self.batches[b as usize];
                let f = f as usize;
                let start = if f == 0 { 0 } else { batch.files[f - 1].0 as usize };
                out.push(to_path(join(&batch.dir, &batch.names[start..batch.files[f].0 as usize])));
            }
        }
        out
    }
}

//! Finds files with the same content, cheapest test first: size, then small
//! samples, then (unless `quick`) every byte.

use rayon::prelude::*;
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const EDGE: u64 = 16 * 1024;
const MIDDLE: u64 = 4 * 1024;
/// Files up to this size are read whole at the sample step.
const SMALL: u64 = 64 * 1024;

/// What the disk says about a file; used again just before deleting, to be
/// sure it is still the file that was compared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub dev: u64,
    pub ino: u64,
    pub size: u64,
    pub mtime: i128,
}

/// One file on disk. Hard links (several names for one file) are all in `paths`.
#[derive(Clone, Debug)]
pub struct Item {
    pub paths: Vec<PathBuf>,
    pub stamp: Stamp,
    /// How many names the file has in all, including any outside the search.
    pub links: u64,
}

pub struct Meta {
    pub stamp: Stamp,
    pub links: u64,
    /// The content is in the cloud, not on this disk; reading would download it.
    pub cloud: bool,
}

fn mtime(m: &std::fs::Metadata) -> i128 {
    match m.modified().map(|t| t.duration_since(std::time::UNIX_EPOCH)) {
        Ok(Ok(d)) => d.as_nanos() as i128,
        Ok(Err(e)) => -(e.duration().as_nanos() as i128),
        Err(_) => 0,
    }
}

/// None if it is gone, unreadable, or not an ordinary file.
#[cfg(unix)]
pub fn meta(p: &Path) -> Option<Meta> {
    use std::os::unix::fs::MetadataExt;
    let m = p.symlink_metadata().ok()?;
    if !m.is_file() {
        return None;
    }
    #[cfg(target_os = "macos")]
    let cloud = {
        const SF_DATALESS: u32 = 0x4000_0000;
        std::os::macos::fs::MetadataExt::st_flags(&m) & SF_DATALESS != 0
    };
    #[cfg(not(target_os = "macos"))]
    let cloud = false;
    Some(Meta { stamp: Stamp { dev: m.dev(), ino: m.ino(), size: m.len(), mtime: mtime(&m) }, links: m.nlink(), cloud })
}

#[cfg(windows)]
pub fn meta(p: &Path) -> Option<Meta> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_FLAG_OPEN_REPARSE_POINT, GetFileInformationByHandle,
    };
    let m = p.symlink_metadata().ok()?;
    if !m.is_file() {
        return None;
    }
    let cloud = m.file_attributes()
        & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS | FILE_ATTRIBUTE_RECALL_ON_OPEN)
        != 0;
    // Opened for its details only, which never downloads the content.
    let f = std::fs::OpenOptions::new().access_mode(0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(p).ok()?;
    let mut i: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut i) } == 0 {
        return None;
    }
    let ino = ((i.nFileIndexHigh as u64) << 32) | i.nFileIndexLow as u64;
    Some(Meta {
        stamp: Stamp { dev: i.dwVolumeSerialNumber as u64, ino, size: m.len(), mtime: mtime(&m) },
        links: i.nNumberOfLinks as u64,
        cloud,
    })
}

type Hash = [u8; 32];

/// The first and last 16K and three pieces from between; small files whole.
fn sample(p: &Path, size: u64) -> io::Result<Hash> {
    let mut f = File::open(p)?;
    let mut h = blake3::Hasher::new();
    let mut buf = [0u8; EDGE as usize];
    let mut piece = |f: &mut File, len: u64| -> io::Result<()> {
        let b = &mut buf[..len as usize];
        f.read_exact(b)?;
        h.update(b);
        Ok(())
    };
    if size <= SMALL {
        let mut left = size;
        while left > 0 {
            let n = left.min(EDGE);
            piece(&mut f, n)?;
            left -= n;
        }
    } else {
        piece(&mut f, EDGE)?;
        for i in 1..=3 {
            f.seek(SeekFrom::Start(size / 4 * i))?;
            piece(&mut f, MIDDLE)?;
        }
        f.seek(SeekFrom::Start(size - EDGE))?;
        piece(&mut f, EDGE)?;
    }
    Ok(*h.finalize().as_bytes())
}

fn whole(p: &Path, size: u64, done: &AtomicU64) -> io::Result<Hash> {
    let mut f = File::open(p)?;
    let mut h = blake3::Hasher::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut total = 0;
    loop {
        let n = match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        h.update(&buf[..n]);
        total += n as u64;
        done.fetch_add(n as u64, Ordering::Relaxed);
    }
    if total != size {
        return Err(io::Error::other("changed while being read"));
    }
    Ok(*h.finalize().as_bytes())
}

/// Hash every item and split into groups of equal disk, size and hash.
fn split(
    items: Vec<Item>,
    disk: &(dyn Fn(&Item) -> u64 + Sync),
    unreadable: &AtomicU64,
    hash: impl Fn(&Item) -> io::Result<Hash> + Sync,
) -> Vec<Vec<Item>> {
    let hashed: Vec<_> = items
        .into_par_iter()
        .with_max_len(1)
        .filter_map(|it| match hash(&it) {
            Ok(h) => Some(((disk(&it), it.stamp.size, h), it)),
            Err(_) => {
                unreadable.fetch_add(1, Ordering::Relaxed);
                None
            }
        })
        .collect();
    let mut map: HashMap<(u64, u64, Hash), Vec<Item>> = HashMap::new();
    for (k, it) in hashed {
        map.entry(k).or_default().push(it);
    }
    map.into_values().filter(|g| g.len() > 1).collect()
}

#[derive(Default)]
pub struct Found {
    /// Each group holds two or more separate files with the same content.
    pub groups: Vec<Vec<Item>>,
    pub unreadable: u64,
    pub cloud: u64,
    /// Files on disks that `usable` turned down.
    pub unusable: u64,
}

/// `usable`, if given, is asked once per disk (with a file on it) whether the
/// disk is of use; then files are compared only with others on the same disk.
pub fn find(
    paths: Vec<PathBuf>,
    quick: bool,
    cloud: bool,
    mut usable: Option<&mut dyn FnMut(u64, &Path) -> bool>,
    say: &(dyn Fn(String) + Sync),
) -> Found {
    let per_disk = usable.is_some();
    let disk = |it: &Item| if per_disk { it.stamp.dev } else { 0 };
    let mut disks: HashMap<u64, bool> = HashMap::new();
    let mut unusable = 0;
    let mut skipped_cloud = 0;
    let unreadable = AtomicU64::new(0);

    // Ask the disk again, and put hard links together as one file.
    let metas: Vec<_> = paths.into_par_iter().filter_map(|p| meta(&p).map(|m| (p, m))).collect();
    let mut files: HashMap<(u64, u64), Item> = HashMap::new();
    let mut alone: Vec<Item> = Vec::new();
    for (p, m) in metas {
        if let Some(ask) = usable.as_mut()
            && !*disks.entry(m.stamp.dev).or_insert_with(|| ask(m.stamp.dev, &p))
        {
            unusable += 1;
            continue;
        }
        if m.cloud && !cloud {
            skipped_cloud += 1;
            continue;
        }
        use std::collections::hash_map::Entry;
        let item = Item { paths: vec![p], stamp: m.stamp, links: m.links };
        match files.entry((m.stamp.dev, m.stamp.ino)) {
            // Some disks (exFAT, FAT, network) have no real file numbers, so
            // the same number alone does not make two names one file.
            _ if m.stamp.ino == 0 => alone.push(item),
            Entry::Vacant(e) => {
                e.insert(item);
            }
            Entry::Occupied(e) if e.get().stamp != m.stamp => alone.push(item),
            Entry::Occupied(mut e) if m.links > 1 => e.get_mut().paths.extend(item.paths),
            // One name, seen twice by different routes: once is enough.
            Entry::Occupied(_) => {}
        }
    }
    let mut count: HashMap<(u64, u64), u32> = HashMap::new();
    for it in files.values().chain(&alone) {
        *count.entry((disk(it), it.stamp.size)).or_default() += 1;
    }
    let mut items: Vec<Item> = files.into_values().chain(alone).filter(|it| count[&(disk(it), it.stamp.size)] > 1).collect();
    for it in &mut items {
        it.paths.sort();
    }
    // Neighbors in a folder are often neighbors on the disk.
    items.par_sort_by(|a, b| a.paths[0].cmp(&b.paths[0]));

    say(format!("Comparing samples of {} files that share a size...", items.len()));
    let groups = split(items, &disk, &unreadable, |it| sample(&it.paths[0], it.stamp.size));

    let (mut done, check): (Vec<_>, Vec<_>) = groups.into_iter().partition(|g| quick || g[0].stamp.size <= SMALL);
    if !check.is_empty() {
        let mut items: Vec<Item> = check.into_iter().flatten().collect();
        items.par_sort_by(|a, b| a.paths[0].cmp(&b.paths[0]));
        let total: u64 = items.iter().map(|i| i.stamp.size).sum();
        say(format!("Reading {} likely duplicates in full ({})...", items.len(), crate::human(total)));
        let read = AtomicU64::new(0);
        let last = AtomicU64::new(0);
        done.extend(split(items, &disk, &unreadable, |it| {
            let h = whole(&it.paths[0], it.stamp.size, &read);
            let r = read.load(Ordering::Relaxed);
            let step = (total / 20).max(1 << 30);
            let l = last.load(Ordering::Relaxed);
            if r >= l + step && last.compare_exchange(l, r, Ordering::Relaxed, Ordering::Relaxed).is_ok() {
                say(format!("  {} of {}", crate::human(r), crate::human(total)));
            }
            h
        }));
    }
    for g in &mut done {
        g.sort_by(|a, b| a.paths[0].cmp(&b.paths[0]));
    }
    // Biggest saving first.
    done.sort_by(|a, b| {
        let w = |g: &Vec<Item>| g[0].stamp.size * (g.len() as u64 - 1);
        w(b).cmp(&w(a)).then_with(|| a[0].paths[0].cmp(&b[0].paths[0]))
    });
    Found { groups: done, unreadable: unreadable.into_inner(), cloud: skipped_cloud, unusable }
}

//! `--link`: every copy keeps its place and name, but they share one piece of
//! disk space. A clone where the disk can (the copies stay independent:
//! changing one makes new space for the change), otherwise a hard link (the
//! names become one file).

use crate::find::Item;
use std::io;
use std::path::{Path, PathBuf};

/// What a disk can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)] // no system uses all of them
pub enum Can {
    Clone,
    HardLink,
    /// Known only by trying.
    Either,
    Nothing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Done {
    Cloned,
    HardLinked,
}

/// What the disk holding `p` can do, and the name of its file system.
pub fn can(p: &Path) -> (Can, String) {
    sys::can(p)
}

/// True if the two files are known to share all their space already, or to
/// take none, so that linking them would free nothing.
pub fn shared(a: &Path, b: &Path) -> bool {
    sys::shared(a, b).unwrap_or(false)
}

/// Make `dup` share the space of `keep`. `still` is asked at the last moment
/// whether both are the files that were compared.
pub fn link(keep: &Item, dup: &Item, can: Can, still: &dyn Fn() -> bool) -> Result<Done, String> {
    let from = &keep.paths[0];
    let first = &dup.paths[0];
    let mut how = Done::HardLinked;
    if can != Can::HardLink {
        match sys::clone_in_place(from, first, dup.stamp.size) {
            Some(Ok(())) => return Ok(Done::Cloned),
            Some(Err(e)) if can == Can::Either && unsupported(&e) => {}
            Some(Err(e)) => return Err(e.to_string()),
            None => how = Done::Cloned,
        }
    }
    if dup.links != dup.paths.len() as u64 {
        return Err("it has another name outside this search, so no space would come back".into());
    }
    if how == Done::HardLinked {
        same_access(from, first)?;
    }
    for (n, p) in dup.paths.iter().enumerate() {
        let r = swap(p, still, |tmp| match how {
            Done::Cloned if n == 0 => sys::clone_new(from, p, tmp),
            // The other names of this file follow it to its new self.
            Done::Cloned => std::fs::hard_link(first, tmp),
            Done::HardLinked => std::fs::hard_link(from, tmp),
        });
        if let Err(e) = r {
            return Err(if n > 0 { format!("only some of its names were linked: {e}") } else { e.to_string() });
        }
    }
    Ok(how)
}

fn unsupported(e: &io::Error) -> bool {
    #[cfg(unix)]
    return matches!(e.raw_os_error(), Some(libc::EOPNOTSUPP | libc::ENOTTY | libc::ENOSYS));
    #[cfg(not(unix))]
    return e.kind() == io::ErrorKind::Unsupported;
}

/// A hard link has one owner and one set of permissions for all its names, so
/// linking files that differ would change who can read one of them.
fn same_access(_a: &Path, _b: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let get = |p: &Path| p.symlink_metadata().map(|m| (m.uid(), m.gid(), m.mode())).map_err(|e| e.to_string());
        if get(_a)? != get(_b)? {
            return Err("its owner or permissions differ, and a hard link has only one set".into());
        }
    }
    Ok(())
}

/// Build the new file beside `p` under a temporary name, then put it in place
/// in one step, so `p` is never missing.
fn swap(p: &Path, still: &dyn Fn() -> bool, make: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
    let tmp: PathBuf = p.with_file_name(format!(".f2d2-{}.tmp", std::process::id()));
    if tmp.symlink_metadata().is_ok() {
        return Err(io::Error::other(format!("{} is in the way", tmp.display())));
    }
    let r = make(&tmp).and_then(|_| {
        if !still() {
            return Err(io::Error::other("changed since it was compared"));
        }
        sys::put_in_place(&tmp, p)
    });
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

#[cfg(target_os = "macos")]
mod sys {
    use super::*;
    use std::ffi::{CStr, CString, c_void};
    use std::os::unix::ffi::OsStrExt;

    fn c(p: &Path) -> io::Result<CString> {
        CString::new(p.as_os_str().as_bytes()).map_err(io::Error::other)
    }

    fn ok(r: i32) -> io::Result<()> {
        if r == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
    }

    fn attrs() -> libc::attrlist {
        let mut a: libc::attrlist = unsafe { std::mem::zeroed() };
        a.bitmapcount = 5;
        a
    }

    pub fn can(p: &Path) -> (Can, String) {
        const ATTR_VOL_INFO: u32 = 0x8000_0000;
        const ATTR_VOL_CAPABILITIES: u32 = 0x2_0000;
        const FORMAT_HARDLINKS: u32 = 0x4;
        const INTERFACE_CLONE: u32 = 0x1_0000;
        let none = (Can::Nothing, String::from("unknown disk"));
        let Ok(path) = c(p) else { return none };
        let mut fs: libc::statfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statfs(path.as_ptr(), &mut fs) } != 0 {
            return none;
        }
        let name = unsafe { CStr::from_ptr(fs.f_fstypename.as_ptr()) }.to_string_lossy().into_owned();
        let mut a = attrs();
        a.volattr = ATTR_VOL_INFO | ATTR_VOL_CAPABILITIES;
        // length, four words of abilities, four words saying which are known
        let mut b = [0u32; 9];
        let r = unsafe {
            libc::getattrlist(fs.f_mntonname.as_ptr(), &mut a as *mut _ as *mut c_void, b.as_mut_ptr() as *mut c_void, 36, 0)
        };
        let can = if r != 0 {
            Can::Nothing
        } else if b[2] & b[6] & INTERFACE_CLONE != 0 {
            Can::Clone
        } else if b[1] & b[5] & FORMAT_HARDLINKS != 0 {
            Can::HardLink
        } else {
            Can::Nothing
        };
        (can, name)
    }

    /// Files that share all their space have the same clone number.
    fn clone_id(p: &Path) -> Option<u64> {
        const ATTR_CMNEXT_CLONEID: u32 = 0x100;
        const FSOPT_ATTR_CMN_EXTENDED: u32 = 0x20;
        let path = c(p).ok()?;
        let mut a = attrs();
        a.forkattr = ATTR_CMNEXT_CLONEID;
        let mut b = [0u32; 3];
        let r = unsafe {
            libc::getattrlist(
                path.as_ptr(),
                &mut a as *mut _ as *mut c_void,
                b.as_mut_ptr() as *mut c_void,
                12,
                FSOPT_ATTR_CMN_EXTENDED,
            )
        };
        let id = b[1] as u64 | (b[2] as u64) << 32;
        (r == 0 && b[0] == 12 && id != 0).then_some(id)
    }

    pub fn shared(a: &Path, b: &Path) -> Option<bool> {
        Some(clone_id(a)? == clone_id(b)?)
    }

    pub fn clone_in_place(_from: &Path, _to: &Path, _size: u64) -> Option<io::Result<()>> {
        None
    }

    /// `tmp` gets the content of `from`, and everything else (dates,
    /// permissions, tags) from `like`.
    pub fn clone_new(from: &Path, like: &Path, tmp: &Path) -> io::Result<()> {
        use std::os::macos::fs::MetadataExt;
        const CLONE_NOFOLLOW: u32 = 1;
        const UF_COMPRESSED: u32 = 0x20;
        let m = like.symlink_metadata()?;
        // These keep their content among the extra details that are replaced below.
        if (m.st_flags() | from.symlink_metadata()?.st_flags()) & UF_COMPRESSED != 0 {
            return Err(io::Error::other("macOS already keeps it compressed"));
        }
        let (from, like, tmp) = (c(from)?, c(like)?, c(tmp)?);
        unsafe {
            ok(libc::clonefile(from.as_ptr(), tmp.as_ptr(), CLONE_NOFOLLOW))?;
            let n = libc::listxattr(tmp.as_ptr(), std::ptr::null_mut(), 0, libc::XATTR_NOFOLLOW);
            let mut names = vec![0u8; n.max(0) as usize];
            let n = libc::listxattr(tmp.as_ptr(), names.as_mut_ptr() as *mut _, names.len(), libc::XATTR_NOFOLLOW);
            for name in names[..n.max(0) as usize].split_inclusive(|&b| b == 0) {
                libc::removexattr(tmp.as_ptr(), name.as_ptr() as *const _, libc::XATTR_NOFOLLOW);
            }
            ok(libc::copyfile(like.as_ptr(), tmp.as_ptr(), std::ptr::null_mut(), libc::COPYFILE_METADATA))?;
            // The date created, which copyfile leaves out.
            let mut a = attrs();
            a.commonattr = 0x200; // ATTR_CMN_CRTIME
            let mut t = libc::timespec { tv_sec: m.st_birthtime(), tv_nsec: m.st_birthtime_nsec() };
            ok(libc::setattrlist(
                tmp.as_ptr(),
                &mut a as *mut _ as *mut c_void,
                &mut t as *mut _ as *mut c_void,
                size_of::<libc::timespec>(),
                0,
            ))
        }
    }

    pub fn put_in_place(tmp: &Path, p: &Path) -> io::Result<()> {
        std::fs::rename(tmp, p)
    }
}

#[cfg(target_os = "linux")]
mod sys {
    use super::*;
    use std::ffi::CString;
    use std::fs::File;
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;

    pub fn can(p: &Path) -> (Can, String) {
        let mut s: libc::statfs = unsafe { std::mem::zeroed() };
        let r = CString::new(p.as_os_str().as_bytes()).map(|c| unsafe { libc::statfs(c.as_ptr(), &mut s) });
        if r != Ok(0) {
            return (Can::Nothing, "unknown disk".into());
        }
        let (can, name) = match s.f_type as u32 {
            0x9123_683E => (Can::Clone, "btrfs"),
            0xCA45_1A4E => (Can::Clone, "bcachefs"),
            0x5846_5342 => (Can::Either, "xfs"), // depends on how it was made
            0xEF53 => (Can::HardLink, "ext4"),
            0xF2F5_2010 => (Can::HardLink, "f2fs"),
            0x0102_1994 => (Can::HardLink, "tmpfs"),
            0x5346_544E | 0x7366_746E => (Can::HardLink, "ntfs"),
            0x4D44 => (Can::Nothing, "FAT"),
            0x2011_BAB0 => (Can::Nothing, "exFAT"),
            0x9660 => (Can::Nothing, "a CD image"),
            0x1501_3346 => (Can::Nothing, "a DVD image"),
            0x7371_7368 => (Can::Nothing, "squashfs"),
            other => return (Can::Either, format!("file system {other:x}")),
        };
        (can, name.into())
    }

    #[repr(C)]
    #[derive(Default)]
    struct Dedupe {
        src_offset: u64,
        src_length: u64,
        dest_count: u16,
        reserved1: u16,
        reserved2: u32,
        dest_fd: i64,
        dest_offset: u64,
        bytes_deduped: u64,
        status: i32,
        reserved3: u32,
    }

    /// The kernel compares the bytes itself and shares them only if they are
    /// the same. The file stays the same file, with its dates and names.
    pub fn clone_in_place(from: &Path, to: &Path, size: u64) -> Option<io::Result<()>> {
        const FIDEDUPERANGE: u64 = 0xC018_9436;
        let go = || -> io::Result<()> {
            let (a, b) = (File::open(from)?, File::open(to)?);
            let mut at = 0;
            while at < size {
                let mut d = Dedupe {
                    src_offset: at,
                    src_length: (size - at).min(16 << 20),
                    dest_count: 1,
                    dest_fd: b.as_raw_fd() as i64,
                    dest_offset: at,
                    ..Default::default()
                };
                if unsafe { libc::ioctl(a.as_raw_fd(), FIDEDUPERANGE as _, &mut d) } != 0 {
                    return Err(io::Error::last_os_error());
                }
                match d.status {
                    0 if d.bytes_deduped > 0 => at += d.bytes_deduped,
                    0 => return Err(io::Error::other("the disk would not share it")),
                    1 => return Err(io::Error::other("changed since it was compared")),
                    e => return Err(io::Error::from_raw_os_error(-e)),
                }
            }
            Ok(())
        };
        Some(go())
    }

    pub fn clone_new(_from: &Path, _like: &Path, _tmp: &Path) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    /// Where the file sits on the disk: (place in file, place on disk, length).
    fn places(p: &Path) -> Option<Vec<(u64, u64, u64)>> {
        const FS_IOC_FIEMAP: u64 = 0xC020_660B;
        const N: usize = 256;
        const LAST: u32 = 1;
        const INLINE: u32 = 0x200;
        const NO_PLACE: u32 = 0x2 | 0x4; // unknown, not written yet
        #[repr(C)]
        #[derive(Clone, Copy)]
        struct Extent {
            logical: u64,
            physical: u64,
            length: u64,
            r1: [u64; 2],
            flags: u32,
            r2: [u32; 3],
        }
        #[repr(C)]
        struct Map {
            start: u64,
            length: u64,
            flags: u32,
            mapped: u32,
            count: u32,
            r: u32,
            e: [Extent; N],
        }
        let f = File::open(p).ok()?;
        let mut out: Vec<(u64, u64, u64)> = Vec::new();
        let mut start = 0;
        loop {
            let mut m: Map = unsafe { std::mem::zeroed() };
            (m.start, m.length, m.flags, m.count) = (start, u64::MAX - start, 1, N as u32);
            if unsafe { libc::ioctl(f.as_raw_fd(), FS_IOC_FIEMAP as _, &mut m) } != 0 {
                return None;
            }
            let got = &m.e[..(m.mapped as usize).min(N)];
            for e in got {
                if e.flags & NO_PLACE != 0 {
                    return None;
                }
                // Tiny Btrfs files are kept with their name and take no space of their own.
                if e.flags & INLINE != 0 {
                    return Some(Vec::new());
                }
                match out.last_mut() {
                    Some(l) if l.0 + l.2 == e.logical && l.1 + l.2 == e.physical => l.2 += e.length,
                    _ => out.push((e.logical, e.physical, e.length)),
                }
                start = e.logical + e.length;
            }
            if got.last().is_none_or(|e| e.flags & LAST != 0) {
                return Some(out);
            }
        }
    }

    pub fn shared(a: &Path, b: &Path) -> Option<bool> {
        let a = places(a)?;
        Some(a == places(b)?)
    }

    pub fn put_in_place(tmp: &Path, p: &Path) -> io::Result<()> {
        std::fs::rename(tmp, p)
    }
}

#[cfg(windows)]
mod sys {
    use super::*;
    use std::ffi::c_void;
    use std::fs::{File, OpenOptions};
    use std::io::Read;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_SHARE_READ, GetDiskFreeSpaceW, GetVolumeInformationW, GetVolumePathNameW, ReplaceFileW,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;

    fn wide(p: &Path) -> Vec<u16> {
        p.as_os_str().encode_wide().chain(Some(0)).collect()
    }

    fn ok(r: i32) -> io::Result<()> {
        if r != 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
    }

    fn volume(p: &Path) -> io::Result<Vec<u16>> {
        let mut v = vec![0u16; 1024];
        ok(unsafe { GetVolumePathNameW(wide(p).as_ptr(), v.as_mut_ptr(), v.len() as u32) })?;
        Ok(v)
    }

    /// The size of the pieces the disk hands out.
    fn cluster(p: &Path) -> io::Result<u64> {
        let (mut per, mut sector, mut a, mut b) = (0u32, 0u32, 0u32, 0u32);
        ok(unsafe { GetDiskFreeSpaceW(volume(p)?.as_ptr(), &mut per, &mut sector, &mut a, &mut b) })?;
        Ok((per as u64 * sector as u64).max(1))
    }

    pub fn can(p: &Path) -> (Can, String) {
        const BLOCK_REFCOUNTING: u32 = 0x0800_0000;
        const HARD_LINKS: u32 = 0x0040_0000;
        let (mut flags, mut fs) = (0u32, [0u16; 64]);
        let r = volume(p).and_then(|v| {
            use std::ptr::null_mut;
            ok(unsafe {
                GetVolumeInformationW(v.as_ptr(), null_mut(), 0, null_mut(), null_mut(), &mut flags, fs.as_mut_ptr(), 64)
            })
        });
        if r.is_err() {
            return (Can::Nothing, "unknown disk".into());
        }
        let can = if flags & BLOCK_REFCOUNTING != 0 {
            Can::Clone
        } else if flags & HARD_LINKS != 0 {
            Can::HardLink
        } else {
            Can::Nothing
        };
        (can, String::from_utf16_lossy(&fs[..fs.iter().position(|&c| c == 0).unwrap_or(64)]))
    }

    /// Where the file sits on the disk: (first cluster in the file, place on
    /// disk, clusters). None for a tiny file, which is kept with its name.
    fn places(p: &Path) -> Option<Vec<(i64, i64, i64)>> {
        const FSCTL_GET_RETRIEVAL_POINTERS: u32 = 0x0009_0073;
        const ERROR_MORE_DATA: i32 = 234;
        let f = File::open(p).ok()?;
        // Whole clusters only: Windows gives each clone a last, partly filled
        // cluster of its own, and may set space aside past the end.
        let used = (f.metadata().ok()?.len() / cluster(p).ok()?) as i64;
        let mut out: Vec<(i64, i64, i64)> = Vec::new();
        let mut start = 0i64;
        loop {
            // How many pieces, the first cluster, then the pieces.
            let mut b = [0i64; 2 + 2 * 512];
            let mut got = 0;
            let r = ok(unsafe {
                DeviceIoControl(
                    f.as_raw_handle(),
                    FSCTL_GET_RETRIEVAL_POINTERS,
                    &start as *const _ as *const c_void,
                    8,
                    b.as_mut_ptr() as *mut c_void,
                    size_of_val(&b) as u32,
                    &mut got,
                    std::ptr::null_mut(),
                )
            });
            let more = matches!(&r, Err(e) if e.raw_os_error() == Some(ERROR_MORE_DATA));
            let n = (b[0] as u32 as usize).min(512);
            if (r.is_err() && !more) || n == 0 {
                return None;
            }
            let mut at = b[1];
            for c in b[2..2 + 2 * n].chunks(2) {
                let (end, place) = (c[0].min(used), c[1]);
                if at < end {
                    // A hole, or data Windows has not written out yet.
                    if place < 0 {
                        return None;
                    }
                    match out.last_mut() {
                        Some(l) if l.0 + l.2 == at && l.1 + l.2 == place => l.2 += end - at,
                        _ => out.push((at, place, end - at)),
                    }
                }
                at = c[0];
            }
            start = b[2 * n];
            if !more {
                return (!out.is_empty()).then_some(out);
            }
        }
    }

    pub fn shared(a: &Path, b: &Path) -> Option<bool> {
        Some(places(a)? == places(b)?)
    }

    pub fn clone_in_place(_from: &Path, _to: &Path, _size: u64) -> Option<io::Result<()>> {
        None
    }

    pub fn clone_new(from: &Path, _like: &Path, tmp: &Path) -> io::Result<()> {
        const FSCTL_DUPLICATE_EXTENTS_TO_FILE: u32 = 0x0009_8344;
        #[repr(C)]
        struct Extents {
            file: *mut c_void,
            from: i64,
            to: i64,
            bytes: i64,
        }
        let cluster = cluster(from)?;
        // Nobody may write to the source meanwhile.
        let mut src = OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(from)?;
        let size = src.metadata()?.len();
        let mut dst: File = OpenOptions::new().read(true).write(true).create_new(true).open(tmp)?;
        dst.set_len(size)?;
        let mut at = 0;
        while at < size {
            let n = (size - at).next_multiple_of(cluster).min(1 << 30);
            let x = Extents { file: src.as_raw_handle(), from: at as i64, to: at as i64, bytes: n as i64 };
            let mut got = 0;
            ok(unsafe {
                DeviceIoControl(
                    dst.as_raw_handle(),
                    FSCTL_DUPLICATE_EXTENTS_TO_FILE,
                    &x as *const _ as *const c_void,
                    size_of::<Extents>() as u32,
                    std::ptr::null_mut(),
                    0,
                    &mut got,
                    std::ptr::null_mut(),
                )
            })?;
            at += n;
        }
        dst.sync_all()?;
        // Trust, but check: the old file is about to go.
        let (mut x, mut y) = (vec![0u8; 1 << 20], vec![0u8; 1 << 20]);
        let mut left = size;
        while left > 0 {
            let n = left.min(1 << 20) as usize;
            src.read_exact(&mut x[..n])?;
            dst.read_exact(&mut y[..n])?;
            if x[..n] != y[..n] {
                return Err(io::Error::other("the clone did not match"));
            }
            left -= n as u64;
        }
        Ok(())
    }

    pub fn put_in_place(tmp: &Path, p: &Path) -> io::Result<()> {
        // A hard link must simply take the name; ReplaceFile would copy p's
        // details onto the file all the names share.
        if crate::find::meta(tmp).is_none_or(|m| m.links > 1) {
            return std::fs::rename(tmp, p);
        }
        // Keeps the permissions, attributes and creation date of p.
        let changed = p.metadata()?.modified()?;
        use std::ptr::null;
        ok(unsafe { ReplaceFileW(wide(p).as_ptr(), wide(tmp).as_ptr(), null(), 0, null(), null()) })?;
        OpenOptions::new().write(true).open(p)?.set_modified(changed)
    }
}

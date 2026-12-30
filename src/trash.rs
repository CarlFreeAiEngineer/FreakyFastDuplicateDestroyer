//! Moves one file to the Trash or Recycle Bin, or deletes it where the disk
//! has none.

use std::path::Path;

#[derive(Debug, PartialEq, Eq)]
pub enum Gone {
    Trashed,
    /// This disk has no Trash, so the file was deleted for good.
    Deleted,
}

#[cfg(target_os = "macos")]
pub fn discard(p: &Path) -> Result<Gone, String> {
    use objc2_foundation::{NSFileManager, NSURL};
    const NO_TRASH_HERE: isize = 3328; // NSFeatureUnsupportedError
    let url = NSURL::from_file_path(p).ok_or("not a full path")?;
    match NSFileManager::defaultManager().trashItemAtURL_resultingItemURL_error(&url, None) {
        Ok(()) => Ok(Gone::Trashed),
        Err(e) if e.code() == NO_TRASH_HERE => {
            std::fs::remove_file(p).map(|_| Gone::Deleted).map_err(|e| e.to_string())
        }
        Err(e) => Err(e.localizedDescription().to_string()),
    }
}

/// The freedesktop.org Trash rules: the home Trash for files on the home
/// disk, otherwise a Trash folder at the top of the file's own disk.
#[cfg(target_os = "linux")]
pub fn discard(p: &Path) -> Result<Gone, String> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    use std::path::PathBuf;
    let dev = p.symlink_metadata().map_err(|e| e.to_string())?.dev();
    let mkdir = |d: &Path| std::fs::DirBuilder::new().recursive(true).mode(0o700).create(d).is_ok();
    let same_disk = |d: &Path| d.symlink_metadata().is_ok_and(|m| m.is_dir() && m.dev() == dev);

    // (Trash folder, folder that the noted path is relative to)
    let mut places: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|d| d.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".local/share")));
    if let Some(home) = data.map(|d| d.join("Trash"))
        && mkdir(&home)
        && same_disk(&home)
    {
        places.push((home, None));
    }
    let mut top = p.parent().ok_or("not a full path")?;
    while let Some(up) = top.parent()
        && same_disk(up)
    {
        top = up;
    }
    let uid = unsafe { libc::getuid() };
    let shared = top.join(".Trash");
    if shared.symlink_metadata().is_ok_and(|m| m.is_dir() && m.mode() & 0o1000 != 0) {
        places.push((shared.join(uid.to_string()), Some(top.into())));
    }
    places.push((top.join(format!(".Trash-{uid}")), Some(top.into())));

    for (trash, base) in places {
        if !mkdir(&trash) || !same_disk(&trash) {
            continue;
        }
        let (files, info) = (trash.join("files"), trash.join("info"));
        if !mkdir(&files) || !mkdir(&info) {
            continue;
        }
        match put(p, &files, &info, base.as_deref()) {
            Ok(()) => return Ok(Gone::Trashed),
            // Same disk by number, but the system will not move between the two.
            Err(e) if e.raw_os_error() == Some(libc::EXDEV) => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    std::fs::remove_file(p).map(|_| Gone::Deleted).map_err(|e| e.to_string())
}

#[cfg(target_os = "linux")]
fn put(p: &Path, files: &Path, info: &Path, base: Option<&Path>) -> std::io::Result<()> {
    use std::io::{ErrorKind, Write};
    use std::os::unix::ffi::OsStrExt;
    let shown = base.and_then(|b| p.strip_prefix(b).ok()).unwrap_or(p);
    let mut enc = String::new();
    for &b in shown.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            enc.push(b as char);
        } else {
            enc.push_str(&format!("%{b:02X}"));
        }
    }
    let now = unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        let (y, mo) = (tm.tm_year + 1900, tm.tm_mon + 1);
        format!("{y:04}-{mo:02}-{:02}T{:02}:{:02}:{:02}", tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec)
    };
    let name = p.file_name().unwrap_or_default();
    // Creating the note reserves the name; the number goes in front so the ending stays.
    for n in 1.. {
        let mut as_name = std::ffi::OsString::new();
        if n > 1 {
            as_name.push(format!("{n}."));
        }
        as_name.push(name);
        let mut note = as_name.clone();
        note.push(".trashinfo");
        let note = info.join(note);
        let mut f = match std::fs::File::create_new(&note) {
            Ok(f) => f,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        let to = files.join(&as_name);
        let r = if to.symlink_metadata().is_ok() {
            None
        } else {
            Some(
                write!(f, "[Trash Info]\nPath={enc}\nDeletionDate={now}\n").and_then(|_| std::fs::rename(p, &to)),
            )
        };
        match r {
            Some(Ok(())) => return Ok(()),
            Some(Err(e)) => {
                let _ = std::fs::remove_file(&note);
                return Err(e);
            }
            None => {
                let _ = std::fs::remove_file(&note);
            }
        }
    }
    unreachable!()
}

#[cfg(windows)]
pub fn discard(p: &Path) -> Result<Gone, String> {
    win::discard(p).map_err(|e| e.message().to_string())
}

#[cfg(windows)]
mod win {
    use super::Gone;
    use std::path::Path;
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    };
    use windows::Win32::UI::Shell::{
        FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOFX_EARLYFAILURE, FOFX_RECYCLEONDELETE,
        FileOperation, IFileOperation, IShellItem, SHCreateItemFromParsingName,
    };
    use windows::core::{HSTRING, Result};

    /// Recycles where Windows can; where the drive has no Recycle Bin (USB
    /// sticks, network folders) or the file is too big for it, Windows
    /// deletes for good. `in_bin` tells the two apart afterwards.
    pub fn discard(p: &Path) -> Result<Gone> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let before = in_bin(p);
            let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            op.SetOperationFlags(
                FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT | FOFX_EARLYFAILURE | FOFX_RECYCLEONDELETE,
            )?;
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(p.as_os_str()), None)?;
            op.DeleteItem(&item, None)?;
            op.PerformOperations()?;
            if op.GetAnyOperationsAborted()?.as_bool() || p.exists() {
                return Err(windows::core::Error::new(windows::Win32::Foundation::E_FAIL, "Windows did not delete it"));
            }
            Ok(if in_bin(p) > before { Gone::Trashed } else { Gone::Deleted })
        }
    }

    /// How many things the Recycle Bin of this file's drive holds.
    fn in_bin(p: &Path) -> i64 {
        use windows::Win32::UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW};
        let mut q = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
        let Some(root) = p.ancestors().last() else { return 0 };
        match unsafe { SHQueryRecycleBinW(&HSTRING::from(root.as_os_str()), &mut q) } {
            Ok(()) => q.i64NumItems,
            Err(_) => 0,
        }
    }
}

//! Windows bulk folder reads (copied from FreakyFastFileFinder, src/windows.rs).

use crate::walk::Listing;
use std::ffi::c_void;
use std::io;
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FIND_FIRST_EX_LARGE_FETCH, FindClose, FindExInfoBasic,
    FindExSearchNameMatch, FindFirstFileExW, FindNextFileW, WIN32_FIND_DATAW,
};

/// A reparse point that stands for another name (junction, symbolic link):
/// never followed, like a symbolic link on Unix.
fn is_name_link(tag: u32) -> bool {
    tag & 0x2000_0000 != 0
}

// ---------- folder reads (any file system) ----------

/// One call returns names, kinds and sizes for a whole buffer of
/// entries; "basic" skips the short DOS names and "large fetch" asks for
/// bigger batches.
pub fn list_dir(path: &[u8], out: &mut Listing) -> io::Result<()> {
    let mut p = String::from_utf8_lossy(path).into_owned();
    if !p.ends_with('\\') {
        p.push('\\');
    }
    p.push('*');
    if p.len() > 240 && !p.starts_with(r"\\") {
        p.insert_str(0, r"\\?\");
    }
    let w: Vec<u16> = p.encode_utf16().chain(Some(0)).collect();
    let mut d = WIN32_FIND_DATAW::default();
    let h = unsafe {
        FindFirstFileExW(
            w.as_ptr(),
            FindExInfoBasic,
            &mut d as *mut _ as *mut c_void,
            FindExSearchNameMatch,
            std::ptr::null(),
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };
    if h == INVALID_HANDLE_VALUE {
        let e = io::Error::last_os_error();
        // An empty drive has no "." entry, so nothing at all matches.
        return if e.raw_os_error() == Some(ERROR_FILE_NOT_FOUND as i32) { Ok(()) } else { Err(e) };
    }
    let mut name = Vec::new();
    loop {
        let n = d.cFileName.iter().position(|&c| c == 0).unwrap_or(d.cFileName.len());
        let nm = &d.cFileName[..n];
        if nm != [46] && nm != [46, 46] {
            name.clear();
            for ch in char::decode_utf16(nm.iter().copied()) {
                let mut b = [0u8; 4];
                name.extend_from_slice(ch.unwrap_or('\u{FFFD}').encode_utf8(&mut b).as_bytes());
            }
            let link = d.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 && is_name_link(d.dwReserved0);
            if link {
                // never followed
            } else if d.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
                out.dir(&name);
            } else {
                out.file(&name, ((d.nFileSizeHigh as u64) << 32) | d.nFileSizeLow as u64);
            }
        }
        if unsafe { FindNextFileW(h, &mut d) } == 0 {
            break;
        }
    }
    unsafe { FindClose(h) };
    Ok(())
}

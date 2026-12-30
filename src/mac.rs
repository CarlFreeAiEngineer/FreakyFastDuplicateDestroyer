//! macOS bulk folder reads (copied from FreakyFastFileFinder, src/mac.rs).

use crate::walk::Listing;
use std::ffi::{c_void, CString};
use std::io;

// ---------- bulk folder read ----------

#[repr(C)]
struct AttrList {
    bitmapcount: u16,
    reserved: u16,
    commonattr: u32,
    volattr: u32,
    dirattr: u32,
    fileattr: u32,
    forkattr: u32,
}

const ATTR_CMN_NAME: u32 = 0x1;
const ATTR_CMN_OBJTYPE: u32 = 0x8;
const ATTR_CMN_ERROR: u32 = 0x2000_0000;
const ATTR_CMN_RETURNED_ATTRS: u32 = 0x8000_0000;
const ATTR_FILE_DATALENGTH: u32 = 0x200;
const VREG: u32 = 1;
const VDIR: u32 = 2;

unsafe extern "C" {
    fn getattrlistbulk(dirfd: i32, alist: *const AttrList, buf: *mut c_void, size: usize, options: u64) -> i32;
}

unsafe fn rd<T: Copy>(p: *const u8) -> T {
    unsafe { std::ptr::read_unaligned(p as *const T) }
}

/// One system call returns names, kinds and sizes for hundreds of
/// entries, where the classic way costs one call per file.
pub fn list_dir(path: &[u8], out: &mut Listing) -> io::Result<()> {
    let c = CString::new(path).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    let fd = unsafe { libc::open(c.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let al = AttrList {
        bitmapcount: 5,
        reserved: 0,
        commonattr: ATTR_CMN_RETURNED_ATTRS | ATTR_CMN_NAME | ATTR_CMN_OBJTYPE | ATTR_CMN_ERROR,
        volattr: 0,
        dirattr: 0,
        fileattr: ATTR_FILE_DATALENGTH,
        forkattr: 0,
    };
    let mut buf = [0u8; 64 * 1024];
    let mut res = Ok(());
    loop {
        let n = unsafe { getattrlistbulk(fd, &al, buf.as_mut_ptr() as *mut c_void, buf.len(), 0) };
        if n < 0 {
            res = Err(io::Error::last_os_error());
            break;
        }
        if n == 0 {
            break;
        }
        let mut p = buf.as_ptr();
        for _ in 0..n {
            unsafe {
                let len: u32 = rd(p);
                let mut q = p.add(4);
                let common: u32 = rd(q);
                let file: u32 = rd(q.add(12));
                q = q.add(20);
                if common & ATTR_CMN_ERROR != 0 {
                    q = q.add(4);
                }
                let mut name: &[u8] = &[];
                if common & ATTR_CMN_NAME != 0 {
                    let off: i32 = rd(q);
                    let nlen: u32 = rd(q.add(4));
                    name = std::slice::from_raw_parts(q.offset(off as isize), (nlen as usize).saturating_sub(1));
                    q = q.add(8);
                }
                let mut kind = 0u32;
                if common & ATTR_CMN_OBJTYPE != 0 {
                    kind = rd(q);
                    q = q.add(4);
                }
                let mut size = 0u64;
                if file & ATTR_FILE_DATALENGTH != 0 {
                    size = rd::<i64>(q) as u64;
                }
                match kind {
                    VDIR => out.dir(name),
                    VREG => out.file(name, size),
                    _ => {} // links, pipes, devices
                }
                p = p.add(len as usize);
            }
        }
    }
    unsafe { libc::close(fd) };
    res
}

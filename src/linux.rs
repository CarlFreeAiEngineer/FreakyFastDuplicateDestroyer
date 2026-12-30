//! Linux raw getdents64 folder reads (copied from FreakyFastFileFinder, src/linux.rs).

use crate::walk::Listing;
use std::cell::RefCell;
use std::ffi::CString;
use std::io;

// ---------- folder reads ----------

thread_local! {
    static BUF: RefCell<Vec<u8>> = RefCell::new(vec![0u8; 256 * 1024]);
}
struct Ent {
    ino: u64,
    name: u32,
    len: u16,
    kind: u8,
}

/// getdents64 returns many names and kinds per call, then one statx per wanted
/// file fetches the size, in inode order, which is the order they sit on disk.
pub fn list_dir(path: &[u8], out: &mut Listing) -> io::Result<()> {
    let c = CString::new(path).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    let fd = unsafe { libc::open(c.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOATIME) };
    let fd = if fd < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::EPERM) {
        unsafe { libc::open(c.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC) }
    } else {
        fd
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let res = BUF.with(|b| {
        let mut buf = b.borrow_mut();
        let mut ents: Vec<Ent> = Vec::new();
        let mut names: Vec<u8> = Vec::new();
        loop {
            let n = unsafe { libc::syscall(libc::SYS_getdents64, fd, buf.as_mut_ptr(), buf.len()) };
            if n < 0 {
                let e = io::Error::last_os_error();
                if e.raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                return Err(e);
            }
            if n == 0 {
                break;
            }
            let mut p = 0usize;
            let n = n as usize;
            while p + 19 <= n {
                // struct linux_dirent64: ino u64, off i64, reclen u16, type u8, name[]
                let ino = u64::from_ne_bytes(buf[p..p + 8].try_into().unwrap());
                let reclen = u16::from_ne_bytes([buf[p + 16], buf[p + 17]]) as usize;
                let kind = buf[p + 18];
                let nm = &buf[p + 19..p + reclen];
                let len = nm.iter().position(|&x| x == 0).unwrap_or(nm.len());
                let nm = &nm[..len];
                if nm != b"." && nm != b".." && len > 0 {
                    ents.push(Ent { ino, name: names.len() as u32, len: len as u16, kind });
                    names.extend_from_slice(nm);
                    names.push(0);
                }
                p += reclen;
            }
        }
        ents.sort_unstable_by_key(|e| e.ino);
        for e in &ents {
            let s = e.name as usize;
            let name = &names[s..s + e.len as usize];
            match e.kind {
                libc::DT_DIR => {
                    out.dir(name);
                    continue;
                }
                // The size costs a system call, so ask only for files the filters want.
                libc::DT_REG if out.wants(name) => {}
                libc::DT_UNKNOWN => {}
                _ => continue,
            }
            let mut st: libc::statx = unsafe { std::mem::zeroed() };
            let r = unsafe {
                libc::statx(
                    fd,
                    names[s..].as_ptr() as *const libc::c_char,
                    libc::AT_SYMLINK_NOFOLLOW | libc::AT_STATX_DONT_SYNC,
                    libc::STATX_SIZE | libc::STATX_TYPE,
                    &mut st,
                )
            };
            if r != 0 {
                continue; // gone since it was listed
            }
            match st.stx_mode as u32 & libc::S_IFMT {
                libc::S_IFDIR => out.dir(name),
                libc::S_IFREG => out.file(name, st.stx_size),
                _ => {}
            }
        }
        Ok(())
    });
    unsafe { libc::close(fd) };
    res
}

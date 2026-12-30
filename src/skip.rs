//! Folders left out unless `--everything` is given or the folder itself is
//! named: places where a second copy is there because a program needs it.

/// Trash folders are never read: what was just thrown away is not a duplicate.
pub fn trash(name: &[u8]) -> bool {
    name == b".Trash"
        || name == b".Trashes"
        || name == b"Trash" && cfg!(target_os = "linux")
        || name.starts_with(b".Trash-")
        || name.eq_ignore_ascii_case(b"$Recycle.Bin")
}

/// Files the system keeps for itself, even with `--everything`. A "._x" file
/// holds the Mac details of the file "x" beside it (on exFAT, FAT and network
/// disks) and must stay as long as x does.
pub fn file(name: &[u8]) -> bool {
    name.starts_with(b"._")
        || [".DS_Store", "Thumbs.db", "desktop.ini"].iter().any(|n| name.eq_ignore_ascii_case(n.as_bytes()))
}

const NAMES: &[&str] = &[
    ".git", ".hg", ".svn", ".jj", "node_modules", "site-packages", ".venv", "venv", "__pycache__",
    "System Volume Information",
];

/// Folders that a program treats as one document or one app.
const BUNDLES: &[&str] = &[
    "app", "framework", "bundle", "plugin", "kext", "xcodeproj", "photoslibrary", "photolibrary", "aplibrary",
    "musiclibrary", "tvlibrary", "imovielibrary", "fcpbundle", "logicx", "band", "sparsebundle", "backupbundle",
    "lrdata", "lrlibrary", "rtfd", "pages", "numbers", "key", "epub",
];

#[cfg(target_os = "macos")]
const SYSTEM: &[&str] =
    &["/System", "/Library", "/usr", "/bin", "/sbin", "/private", "/opt", "/cores", "/dev", "/nix"];
#[cfg(target_os = "linux")]
const SYSTEM: &[&str] = &[
    "/bin", "/boot", "/dev", "/etc", "/lib", "/lib32", "/lib64", "/nix", "/opt", "/proc", "/run", "/sbin", "/snap",
    "/sys", "/usr", "/var",
];
#[cfg(windows)]
const SYSTEM: &[&str] =
    &["Windows", "Program Files", "Program Files (x86)", "ProgramData", "Recovery", "$WinREAgent", "PerfLogs"];

pub fn folder(path: &[u8], name: &[u8]) -> bool {
    if NAMES.iter().any(|n| name.eq_ignore_ascii_case(n.as_bytes())) {
        return true;
    }
    if let Some(dot) = name.iter().rposition(|&b| b == b'.')
        && dot > 0
        && BUNDLES.iter().any(|e| name[dot + 1..].eq_ignore_ascii_case(e.as_bytes()))
    {
        return true;
    }
    system(path, name)
}

#[cfg(windows)]
fn system(path: &[u8], name: &[u8]) -> bool {
    // C:\Windows and the like, and each person's AppData.
    let depth = path.iter().filter(|&&b| b == b'\\').count();
    (depth == 1 && SYSTEM.iter().any(|s| name.eq_ignore_ascii_case(s.as_bytes())))
        || (depth == 3 && name.eq_ignore_ascii_case(b"AppData"))
}

#[cfg(unix)]
fn system(path: &[u8], name: &[u8]) -> bool {
    if SYSTEM.iter().any(|s| path == s.as_bytes()) {
        return true;
    }
    // Each person's program data: /Users/NAME/Library, or ~/.cache and friends.
    let depth = path.iter().filter(|&&b| b == b'/').count();
    if cfg!(target_os = "macos") {
        depth == 3 && path.starts_with(b"/Users/") && name == b"Library"
    } else {
        depth == 3 && path.starts_with(b"/home/") && matches!(name, b".cache" | b".local" | b".config" | b".var" | b"snap")
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn f(p: &str) -> bool {
        folder(p.as_bytes(), p.rsplit(std::path::MAIN_SEPARATOR).next().unwrap().as_bytes())
    }

    #[test]
    fn rules() {
        assert!(f("/x/Foo.app") && f("/x/My Photos.photoslibrary") && f("/x/.git") && f("/usr"));
        assert!(!f("/x/usr") && !f("/x/.app") && !f("/x/photos") && !f("/x/y/z/Library"));
        assert!(trash(b".Trash-1000") && trash(b"$RECYCLE.BIN") && !trash(b"trashy"));
        assert!(file(b"._a.jpg") && file(b".DS_Store") && !file(b".a") && !file(b"_a"));
    }
}

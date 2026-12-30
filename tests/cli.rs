//! Runs the real program on a small folder tree.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Tree(PathBuf);

impl Tree {
    fn new(name: &str) -> Tree {
        let d = std::env::temp_dir().join(format!("f2d2-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        Tree(d.canonicalize().unwrap())
    }
    fn put(&self, p: &str, data: &[u8]) {
        let p = self.0.join(p);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, data).unwrap();
    }
    fn has(&self, p: &str) -> bool {
        self.0.join(p).exists()
    }
    /// (what it printed, exit code)
    fn run(&self, args: &[&str]) -> (String, i32) {
        self.run_at(&self.0, args)
    }
    fn run_at(&self, root: &Path, args: &[&str]) -> (String, i32) {
        let o = Command::new(env!("CARGO_BIN_EXE_f2d2"))
            .arg(root)
            .args(args)
            .env("XDG_DATA_HOME", self.0.join("data"))
            .output()
            .unwrap();
        (String::from_utf8_lossy(&o.stdout).into_owned(), o.status.code().unwrap())
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn big(seed: u8) -> Vec<u8> {
    (0..300_000u32).map(|i| (i.wrapping_mul(2654435761) >> 24) as u8 ^ seed).collect()
}

#[test]
fn finds_only_true_duplicates() {
    let t = Tree::new("find");
    t.put("a.bin", &big(1));
    t.put("sub/b.bin", &big(1));
    let mut near = big(1);
    near[100_000] ^= 1; // between the samples: only a full read sees it
    t.put("near.bin", &near);
    t.put("small1", b"same");
    t.put("small2", b"same");
    t.put("small3", b"diff");
    t.put("._x", b"same");
    t.put("empty1", b"");
    t.put("empty2", b"");
    t.put("Some.app/a.bin", &big(1));
    let (out, code) = t.run(&[]);
    assert_eq!(code, 0);
    assert_eq!(out.matches("copies").count(), 2, "{out}");
    assert!(out.contains("a.bin") && out.contains("b.bin") && out.contains("small1") && out.contains("small2"));
    assert!(!out.contains("near") && !out.contains("small3") && !out.contains("empty") && !out.contains("._x") && !out.contains(".app"));
    assert!(t.run(&["--quick"]).0.contains("near.bin"));
    assert!(t.run(&["--everything"]).0.contains("Some.app"));
    assert!(!t.run(&["--min-size", "1k"]).0.contains("small"));
    assert!(!t.run(&["--regex", "^small"]).0.contains("bin"));
}

#[test]
fn hard_links_are_one_file() {
    let t = Tree::new("links");
    t.put("one", b"hello");
    fs::hard_link(t.0.join("one"), t.0.join("two")).unwrap();
    assert_eq!(t.run(&[]).0, "");
}

#[test]
fn preview_changes_nothing_and_go_needs_a_rule() {
    let t = Tree::new("preview");
    t.put("x", b"hello");
    t.put("longer/x", b"hello");
    let (out, _) = t.run(&["--delete", "longer-path"]);
    assert!(out.contains("would delete") && t.has("x") && t.has("longer/x"));
    assert_eq!(t.run(&["--go"]).1, 2);
}

#[test]
fn delete_in_picks_the_backup() {
    let t = Tree::new("deletein");
    t.put("z/a/very/long/path/song", b"hello");
    t.put(".sync/BAK/1/song", b"hello");
    let (out, code) = t.run(&["--delete-in", ".sync"]);
    let line = out.lines().find(|l| l.contains("would delete")).unwrap_or_default();
    assert!(code == 0 && line.contains(".sync") && out.matches("would delete").count() == 1, "{out}");
}

#[test]
fn link_keeps_every_file() {
    let t = Tree::new("link");
    t.put("a", &big(3));
    t.put("sub/b", &big(3));
    t.put("sub/c", &big(4));
    fs::hard_link(t.0.join("sub/b"), t.0.join("sub/b2")).unwrap();
    let time = |p: &str| fs::metadata(t.0.join(p)).unwrap().modified().unwrap();
    let when = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
    fs::File::options().write(true).open(t.0.join("a")).unwrap().set_modified(when).unwrap();
    let b_time = time("sub/b");
    let (out, code) = t.run(&["--link"]);
    assert!(code == 0 && out.contains("would ") && time("sub/b") == b_time, "{out}");
    let (out, code) = t.run(&["--link", "--go"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(fs::read_dir(t.0.join("sub")).unwrap().count(), 3, "a temporary file was left");
    for p in ["a", "sub/b", "sub/b2"] {
        assert!(fs::read(t.0.join(p)).unwrap() == big(3), "{p}");
    }
    assert!(fs::read(t.0.join("sub/c")).unwrap() == big(4));
    let cloned = out.contains("  cloned");
    if let Ok(want) = std::env::var("F2D2_EXPECT") {
        assert!(out.contains(&format!("  {want}")), "this disk should have {want} them: {out}");
    }
    assert!(cloned || out.contains("  hard linked"), "{out}");
    assert_eq!(time("sub/b"), if cloned { b_time } else { when });
    assert_eq!(t.run(&["--link"]).0, "", "the second run should find nothing to do");
    fs::write(t.0.join("sub/b"), b"new").unwrap();
    assert_eq!(fs::read(t.0.join("sub/b2")).unwrap(), b"new");
    assert_eq!(fs::read(t.0.join("a")).unwrap() == big(3), cloned);
}

// Uses the real Trash, so it runs only where that is asked for.
#[test]
fn go_with_the_real_trash() {
    if std::env::var_os("F2D2_TEST_TRASH").is_none() {
        return;
    }
    let t = Tree::new("realtrash");
    t.put("x.txt", b"hello");
    t.put("longer name/x.txt", b"hello");
    let (out, code) = t.run(&["--delete", "longer-path", "--go"]);
    println!("{out}");
    assert!(code == 0 && t.has("x.txt") && !t.has("longer name/x.txt"), "{out}");
    assert!(out.contains("  trashed") || out.contains("  deleted"), "{out}");
}

// Elsewhere this would fill the real Trash of whoever runs the tests.
#[test]
#[cfg(target_os = "linux")]
fn go_moves_to_trash() {
    let t = Tree::new("go");
    let root = t.0.join("files");
    t.put("files/x y%.txt", b"hello");
    t.put("files/longer/x y%.txt", b"hello");
    t.put("files/longer/still/x y%.txt", b"hello");
    let (out, code) = t.run_at(&root, &["--delete", "longer-path", "--go"]);
    assert_eq!((code, out.matches("  trashed").count()), (0, 2), "{out}");
    assert!(t.has("files/x y%.txt") && !t.has("files/longer/x y%.txt"));
    assert!(t.has("data/Trash/files/x y%.txt") && t.has("data/Trash/files/2.x y%.txt"));
    let note = fs::read_to_string(t.0.join("data/Trash/info/x y%.txt.trashinfo")).unwrap();
    assert!(note.contains("x%20y%25.txt\nDeletionDate=20"), "{note}");
}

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

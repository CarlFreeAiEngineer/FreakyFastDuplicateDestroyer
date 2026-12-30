//! Decides which copy of a group stays. At least one always does.

use crate::find::Item;
use clap::ValueEnum;
use std::cmp::Ordering;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum Rule {
    /// Keep the copy with the shortest path
    LongerPath,
    /// Keep the copy with the longest path
    ShorterPath,
    /// Keep the oldest copy (by date changed)
    Newer,
    /// Keep the newest copy (by date changed)
    Older,
}

fn chars(p: &Path) -> usize {
    p.to_string_lossy().chars().count()
}

fn shortest(i: &Item) -> usize {
    i.paths.iter().map(|p| chars(p)).min().unwrap_or(0)
}

fn longest(i: &Item) -> usize {
    i.paths.iter().map(|p| chars(p)).max().unwrap_or(0)
}

/// `Less` means a is the better one to keep. Ties: the older, then by name.
fn better(rule: Rule, a: &Item, b: &Item) -> Ordering {
    let main = match rule {
        Rule::LongerPath => shortest(a).cmp(&shortest(b)),
        Rule::ShorterPath => longest(b).cmp(&longest(a)),
        Rule::Newer => a.stamp.mtime.cmp(&b.stamp.mtime),
        Rule::Older => b.stamp.mtime.cmp(&a.stamp.mtime),
    };
    main.then(a.stamp.mtime.cmp(&b.stamp.mtime)).then_with(|| a.paths[0].cmp(&b.paths[0]))
}

/// Where `--delete-in` points: one folder, or every folder with this name.
#[derive(Clone, Debug)]
pub enum Place {
    Folder(PathBuf),
    Name(String),
}

impl Place {
    fn holds(&self, file: &Path) -> bool {
        match self {
            Place::Folder(f) => file.starts_with(f),
            Place::Name(n) => file.parent().is_some_and(|d| {
                d.components().any(|c| {
                    let c = c.as_os_str().to_string_lossy();
                    // Upper and lower case differ only on Linux.
                    if cfg!(target_os = "linux") { c == n.as_str() } else { c.to_lowercase() == n.to_lowercase() }
                })
            }),
        }
    }
}

/// For each file of the group: true if it stays. Every copy inside a
/// `keep_in` folder stays; if there is one, all copies elsewhere go.
/// Otherwise copies in a `delete_in` place go if there is one elsewhere, and
/// the rule picks the one to keep of the rest; with no rule, the rest stay.
pub fn choose(group: &[Item], rule: Option<Rule>, keep_in: &[PathBuf], delete_in: &[Place]) -> Vec<bool> {
    let safe: Vec<bool> =
        group.iter().map(|i| i.paths.iter().any(|p| keep_in.iter().any(|k| p.starts_with(k)))).collect();
    if safe.contains(&true) {
        return safe;
    }
    // A file with a name anywhere else counts as being elsewhere.
    let mut rest: Vec<bool> =
        group.iter().map(|i| !i.paths.iter().all(|p| delete_in.iter().any(|d| d.holds(p)))).collect();
    if !rest.contains(&true) {
        rest.fill(true);
    }
    let Some(rule) = rule else { return rest };
    let best = (0..group.len()).filter(|&i| rest[i]).min_by(|&a, &b| better(rule, &group[a], &group[b]));
    (0..group.len()).map(|i| Some(i) == best).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::find::Stamp;

    fn it(p: &str, mtime: i128) -> Item {
        Item { paths: vec![p.into()], stamp: Stamp { dev: 1, ino: 1, size: 1, mtime }, links: 1 }
    }

    #[test]
    fn rules() {
        let g = [it("/a/long/x", 1), it("/b/x", 3), it("/c/x", 2)];
        assert_eq!(choose(&g, Some(Rule::LongerPath), &[], &[]), [false, false, true]); // tie: the older
        assert_eq!(choose(&g, Some(Rule::ShorterPath), &[], &[]), [true, false, false]);
        assert_eq!(choose(&g, Some(Rule::Newer), &[], &[]), [true, false, false]);
        assert_eq!(choose(&g, Some(Rule::Older), &[], &[]), [false, true, false]);
        assert_eq!(choose(&g, None, &[], &[]), [true, true, true]);
        assert_eq!(choose(&g, None, &["/b".into()], &[]), [false, true, false]);
        assert_eq!(choose(&g, Some(Rule::LongerPath), &["/a".into(), "/b".into()], &[]), [true, true, false]);
        assert_eq!(choose(&g, Some(Rule::LongerPath), &["/zzz".into()], &[]), [false, false, true]);
        assert_eq!(choose(&g, None, &["/a/lo".into()], &[]), [true, true, true]); // whole folder names only
    }

    #[test]
    fn delete_in() {
        let g = [it("/m/.bak/1/x", 1), it("/m/long/x", 2), it("/m/x", 3)];
        let bak = [Place::Name(".bak".into())];
        assert_eq!(choose(&g, None, &[], &bak), [false, true, true]);
        assert_eq!(choose(&g, Some(Rule::Newer), &[], &bak), [false, true, false]);
        assert_eq!(choose(&g, None, &["/m/.bak".into()], &bak), [true, false, false]);
        assert_eq!(choose(&g[..1], None, &[], &bak), [true]);
        let only = [it("/m/.bak/1/x", 1), it("/m/.bak/2/x", 2)];
        assert_eq!(choose(&only, None, &[], &bak), [true, true]);
        assert_eq!(choose(&only, Some(Rule::Newer), &[], &bak), [true, false]);
        assert_eq!(choose(&g, None, &[], &[Place::Folder("/m/long".into())]), [true, false, true]);
        assert_eq!(choose(&g, None, &[], &[Place::Name("x".into())]), [true, true, true]); // folders, not files
    }
}

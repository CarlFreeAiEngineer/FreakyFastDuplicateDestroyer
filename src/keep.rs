//! Decides which copy of a group stays. At least one always does.

use crate::find::Item;
use clap::ValueEnum;
use std::cmp::Ordering;
use std::path::PathBuf;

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

fn chars(p: &std::path::Path) -> usize {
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

/// For each file of the group: true if it stays. Every copy inside a
/// `keep_in` folder stays; if there is one, all copies elsewhere go.
/// Otherwise the rule picks the one to keep; with no rule, all stay.
pub fn choose(group: &[Item], rule: Option<Rule>, keep_in: &[PathBuf]) -> Vec<bool> {
    let safe: Vec<bool> =
        group.iter().map(|i| i.paths.iter().any(|p| keep_in.iter().any(|k| p.starts_with(k)))).collect();
    if safe.contains(&true) {
        return safe;
    }
    let Some(rule) = rule else { return vec![true; group.len()] };
    let best = (0..group.len()).min_by(|&a, &b| better(rule, &group[a], &group[b]));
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
        assert_eq!(choose(&g, Some(Rule::LongerPath), &[]), [false, false, true]); // tie: the older
        assert_eq!(choose(&g, Some(Rule::ShorterPath), &[]), [true, false, false]);
        assert_eq!(choose(&g, Some(Rule::Newer), &[]), [true, false, false]);
        assert_eq!(choose(&g, Some(Rule::Older), &[]), [false, true, false]);
        assert_eq!(choose(&g, None, &[]), [true, true, true]);
        assert_eq!(choose(&g, None, &["/b".into()]), [false, true, false]);
        assert_eq!(choose(&g, Some(Rule::LongerPath), &["/a".into(), "/b".into()]), [true, true, false]);
        assert_eq!(choose(&g, Some(Rule::LongerPath), &["/zzz".into()]), [false, false, true]);
        assert_eq!(choose(&g, None, &["/a/lo".into()]), [true, true, true]); // whole folder names only
    }
}

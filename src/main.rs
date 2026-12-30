//! F2D2, the Freaky Fast Duplicate Destroyer: finds files with the same content and moves
//! the extra copies to the Trash. Without `--go` it changes nothing.

mod filter;
mod find;
mod keep;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod mac;
mod skip;
mod trash;
mod walk;
#[cfg(windows)]
mod windows;

use clap::Parser;
use filter::{Filter, Kind, parse_size};
use find::Item;
use keep::Rule;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use trash::Gone;

/// Finds duplicate files, and moves the extra copies to the Trash.
///
/// Without --go it only lists what it found and what it would do.
#[derive(Parser)]
#[command(name = "f2d2", version)]
struct Args {
    /// Folders to search, with everything inside them
    #[arg(required = true)]
    folders: Vec<PathBuf>,

    /// Only these kinds of file (separate several with commas)
    #[arg(short = 't', long = "type", value_enum, value_delimiter = ',')]
    kinds: Vec<Kind>,

    /// Only these file name endings, such as jpg,png (adds to --type)
    #[arg(short, long, value_delimiter = ',')]
    ext: Vec<String>,

    /// Only file names matching this regular expression (upper/lower case ignored)
    #[arg(short, long)]
    regex: Option<String>,

    /// Only files at least this big, such as 500k, 10M, 1.5G
    #[arg(long, value_parser = parse_size, default_value = "1")]
    min_size: u64,

    /// Only files at most this big
    #[arg(long, value_parser = parse_size)]
    max_size: Option<u64>,

    /// Which copies to delete; one copy always stays
    #[arg(short, long, value_enum)]
    delete: Option<Rule>,

    /// Copies in this folder always stay, and copies elsewhere go (can be repeated)
    #[arg(short, long, value_name = "FOLDER")]
    keep_in: Vec<PathBuf>,

    /// Really do it
    #[arg(long)]
    go: bool,

    /// Compare samples only, not every byte: faster, slightly less certain
    #[arg(short, long)]
    quick: bool,

    /// Also look inside apps, photo libraries, .git, node_modules and system folders
    #[arg(long)]
    everything: bool,

    /// Also compare files that are only in the cloud, which downloads them
    #[arg(long)]
    cloud: bool,

    /// Files to read at once; 1 is best for a spinning hard disk
    #[arg(long, value_name = "N")]
    threads: Option<usize>,
}

pub fn human(n: u64) -> String {
    let (mut v, mut u) = (n as f64, 0);
    while v >= 1024.0 && u < 4 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 { format!("{n} bytes") } else { format!("{v:.1} {}", ["", "KB", "MB", "GB", "TB"][u]) }
}

/// A path safe to print: a file name may hold line breaks or terminal codes.
fn show(p: &Path) -> String {
    p.to_string_lossy().chars().map(|c| if c.is_control() { '?' } else { c }).collect()
}

/// The full, real path of a folder.
fn real(p: &Path) -> Result<PathBuf, String> {
    let c = p.canonicalize().map_err(|e| format!("{}: {e}", p.display()))?;
    if !c.is_dir() {
        return Err(format!("{}: not a folder", p.display()));
    }
    // Windows answers \\?\C:\x or \\?\UNC\server\share; the plain form is wanted.
    #[cfg(windows)]
    if let Some(s) = c.to_str() {
        if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            return Ok(PathBuf::from(format!(r"\\{rest}")));
        }
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            return Ok(PathBuf::from(rest));
        }
    }
    Ok(c)
}

/// One disk reached by two routes (a network folder mounted twice) shows one
/// file as two. The same file number and date on "different" disks gives it
/// away; deleting one would delete both.
fn maybe_same(a: &Item, b: &Item) -> bool {
    a.stamp.dev != b.stamp.dev && a.stamp.ino == b.stamp.ino && a.stamp.mtime == b.stamp.mtime
}

fn unchanged(i: &Item) -> bool {
    i.paths.iter().any(|p| find::meta(p).is_some_and(|m| m.stamp == i.stamp))
}

#[derive(Default)]
struct Tally {
    names: u64,
    bytes: u64,
    deleted: u64,
    problems: u64,
}

fn group(out: &mut impl Write, g: &[Item], a: &Args, keep_in: &[PathBuf], t: &mut Tally) -> io::Result<()> {
    let stay = keep::choose(g, a.delete, keep_in);
    writeln!(out, "\n{} copies, {} each", g.len(), human(g[0].stamp.size))?;
    let deciding = a.delete.is_some() || !keep_in.is_empty();
    for (i, _) in g.iter().zip(&stay).filter(|(_, s)| **s) {
        for (n, p) in i.paths.iter().enumerate() {
            let word = if n > 0 { "  same file" } else if deciding { "  keep" } else { "  copy" };
            writeln!(out, "{word:<16}{}", show(p))?;
        }
    }
    for (i, _) in g.iter().zip(&stay).filter(|(_, s)| !**s) {
        let kept = || g.iter().zip(&stay).filter(|(_, s)| **s).map(|(k, _)| k);
        let why_not = if kept().any(|k| maybe_same(k, i)) {
            Some("may be the same file as the kept one, reached another way")
        } else if a.go && !kept().any(unchanged) {
            Some("the kept copy changed since it was compared")
        } else {
            None
        };
        let mut gone = 0;
        for p in &i.paths {
            let problem = match why_not {
                Some(w) => Some(w.to_string()),
                None if !a.go => {
                    writeln!(out, "{:<16}{}", "  would delete", show(p))?;
                    gone += 1;
                    None
                }
                None if find::meta(p).is_none_or(|m| m.stamp != i.stamp) => {
                    Some("changed since it was compared".to_string())
                }
                None => match trash::discard(p) {
                    Ok(how) => {
                        let word = if how == Gone::Trashed { "  trashed" } else { "  deleted" };
                        writeln!(out, "{word:<16}{}", show(p))?;
                        gone += 1;
                        t.deleted += (how == Gone::Deleted) as u64;
                        None
                    }
                    Err(e) => Some(e),
                },
            };
            if let Some(why) = problem {
                writeln!(out, "{:<16}{} ({why})", "  left alone", show(p))?;
                t.problems += 1;
            }
        }
        t.names += gone;
        // Space comes back only when the last name of a file is gone.
        if gone == i.links {
            t.bytes += i.stamp.size;
        }
    }
    Ok(())
}

fn run(a: &Args) -> Result<bool, String> {
    let deciding = a.delete.is_some() || !a.keep_in.is_empty();
    if a.go && !deciding {
        return Err("--go needs to know what to delete: add --delete or --keep-in".into());
    }
    let filter = Filter::new(&a.kinds, &a.ext, a.regex.as_deref(), a.min_size, a.max_size.unwrap_or(u64::MAX))?;
    let mut roots = a.folders.iter().map(|p| real(p)).collect::<Result<Vec<_>, _>>()?;
    let keep_in = a.keep_in.iter().map(|p| real(p)).collect::<Result<Vec<_>, _>>()?;
    // Copies there can only be found if the folder is searched too.
    roots.extend(keep_in.iter().cloned());
    roots.sort();
    roots.dedup_by(|b, a| b.starts_with(a));
    if let Some(n) = a.threads {
        rayon::ThreadPoolBuilder::new().num_threads(n.max(1)).build_global().map_err(|e| e.to_string())?;
    }

    let start = std::time::Instant::now();
    let say = |s: String| eprintln!("{s}");
    say("Reading folders...".into());
    let w = walk::walk(&roots, &filter, a.everything);
    say(format!("{} matching files.", w.files));
    let found = find::find(w.same_size(), a.quick, a.cloud, &say);

    let mut out = BufWriter::new(io::stdout().lock());
    let mut t = Tally::default();
    let mut report = || -> io::Result<()> {
        for g in &found.groups {
            group(&mut out, g, a, &keep_in, &mut t)?;
            if a.go {
                out.flush()?; // what was done must be on record even if stopped
            }
        }
        out.flush()
    };
    match report() {
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => return Ok(true), // as in "f2d2 ... | head"
        r => r.map_err(|e| e.to_string())?,
    }

    let copies: u64 = found.groups.iter().map(|g| g.len() as u64 - 1).sum();
    let bytes: u64 = found.groups.iter().map(|g| (g.len() as u64 - 1) * g[0].stamp.size).sum();
    say(format!(
        "\n{copies} extra copies of {} files, {} in all. {:.1} seconds.",
        found.groups.len(),
        human(bytes),
        start.elapsed().as_secs_f64()
    ));
    if a.go {
        say(format!("Removed {} files, {}.", t.names, human(t.bytes)));
        if t.names > t.deleted {
            say("The space comes back when you empty the Trash.".into());
        }
        if t.deleted > 0 {
            say(format!("{} were deleted for good, because their disk has no Trash.", t.deleted));
        }
    } else if deciding {
        say(format!("Would remove {} files, {}. Nothing was changed; add --go to do it.", t.names, human(t.bytes)));
    }
    for (n, what) in [
        (t.problems, "files left alone, see the list"),
        (w.skipped, "folders skipped (apps, libraries, system folders, Trash; see --everything)"),
        (found.cloud, "files skipped because they are only in the cloud (see --cloud)"),
        (w.unreadable, "folders could not be read"),
        (found.unreadable, "files could not be read"),
    ] {
        if n > 0 {
            say(format!("{n} {what}."));
        }
    }
    Ok(t.problems == 0)
}

fn main() -> ExitCode {
    match run(&Args::parse()) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("f2d2: {e}");
            ExitCode::from(2)
        }
    }
}

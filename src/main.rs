//! F2D2, the Freaky Fast Duplicate Destroyer: finds files with the same content and moves
//! the extra copies to the Trash, or makes them share their space. Without `--go` it changes nothing.

mod filter;
mod find;
mod keep;
mod link;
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
use keep::{Place, Rule};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use trash::Gone;

/// Finds duplicate files, and moves the extra copies to the Trash or makes them share their space.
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

    /// Copies in this folder go if there is a copy elsewhere (can be repeated)
    ///
    /// A plain name, such as .kitchensync or Backups, means every folder with
    /// that name. Write ./NAME for one folder here.
    #[arg(long, value_name = "FOLDER")]
    delete_in: Vec<PathBuf>,

    /// Delete nothing: make the copies on each disk share one piece of space
    ///
    /// Every file stays where it is. Copies become clones where the disk can
    /// do it (changing one leaves the others alone), otherwise hard links
    /// (one file with several names: changing one changes all).
    #[arg(short, long, conflicts_with_all = ["delete", "keep_in", "delete_in", "quick"])]
    link: bool,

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
    /// Copies that shared their space already.
    shared: u64,
}

fn deciding(a: &Args) -> bool {
    a.delete.is_some() || !a.keep_in.is_empty() || !a.delete_in.is_empty()
}

fn group(out: &mut impl Write, g: &[Item], a: &Args, places: (&[PathBuf], &[Place]), t: &mut Tally) -> io::Result<()> {
    let stay = keep::choose(g, a.delete, places.0, places.1);
    writeln!(out, "\n{} copies, {} each", g.len(), human(g[0].stamp.size))?;
    for (i, _) in g.iter().zip(&stay).filter(|(_, s)| **s) {
        for (n, p) in i.paths.iter().enumerate() {
            let word = if n > 0 { "  same file" } else if deciding(a) { "  keep" } else { "  copy" };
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

type Disks = std::collections::HashMap<u64, link::Can>;

fn link_group(out: &mut impl Write, g: &[Item], a: &Args, disks: &Disks, t: &mut Tally) -> io::Result<()> {
    // The oldest is the one the others are linked to, so its date survives.
    let stay = keep::choose(g, Some(Rule::Newer), &[], &[]);
    let k = stay.iter().position(|s| *s).unwrap_or(0);
    let keep = &g[k];
    let can = disks.get(&keep.stamp.dev).copied().unwrap_or(link::Can::Nothing);
    let todo: Vec<&Item> =
        g.iter().enumerate().filter(|(i, d)| *i != k && !link::shared(&keep.paths[0], &d.paths[0])).map(|x| x.1).collect();
    t.shared += (g.len() - 1 - todo.len()) as u64;
    if todo.is_empty() {
        return Ok(());
    }
    // Copies that share space among themselves give it back only once.
    let counts: Vec<bool> = (0..todo.len())
        .map(|i| !todo[..i].iter().any(|e| link::shared(&e.paths[0], &todo[i].paths[0])))
        .collect();
    writeln!(out, "\n{} copies, {} each", todo.len() + 1, human(keep.stamp.size))?;
    writeln!(out, "{:<26} {}", "  original", show(&keep.paths[0]))?;
    for (d, counts) in todo.into_iter().zip(counts) {
        let still = || unchanged(keep) && unchanged(d);
        let word = if !a.go {
            Ok(match can {
                link::Can::Clone => "  would clone",
                link::Can::HardLink => "  would hard link",
                _ => "  would clone or hard link",
            })
        } else if !still() {
            Err("changed since it was compared".to_string())
        } else {
            link::link(keep, d, can, &still).map(|how| match how {
                link::Done::Cloned => "  cloned",
                link::Done::HardLinked => "  hard linked",
            })
        };
        for p in &d.paths {
            match &word {
                Ok(w) => writeln!(out, "{w:<26} {}", show(p))?,
                Err(why) => writeln!(out, "{:<26} {} ({why})", "  left alone", show(p))?,
            }
        }
        if word.is_ok() {
            t.names += 1;
            t.bytes += if counts { d.stamp.size } else { 0 };
        } else {
            t.problems += 1;
        }
    }
    Ok(())
}

fn run(a: &Args) -> Result<bool, String> {
    if a.go && !deciding(a) && !a.link {
        return Err("--go needs to know what to delete: add --delete, --delete-in, --keep-in or --link".into());
    }
    let filter = Filter::new(&a.kinds, &a.ext, a.regex.as_deref(), a.min_size, a.max_size.unwrap_or(u64::MAX))?;
    let mut roots = a.folders.iter().map(|p| real(p)).collect::<Result<Vec<_>, _>>()?;
    let keep_in = a.keep_in.iter().map(|p| real(p)).collect::<Result<Vec<_>, _>>()?;
    // Copies there can only be found if the folder is searched too.
    roots.extend(keep_in.iter().cloned());
    let mut delete_in = Vec::new();
    for p in &a.delete_in {
        let text = p.to_string_lossy();
        delete_in.push(if text.contains(std::path::is_separator) || text == "." || text == ".." {
            let f = real(p)?;
            roots.push(f.clone());
            Place::Folder(f)
        } else {
            Place::Name(text.into_owned())
        });
    }
    roots.sort();
    roots.dedup_by(|b, a| b.starts_with(a));
    if let Some(n) = a.threads {
        rayon::ThreadPoolBuilder::new().num_threads(n.max(1)).build_global().map_err(|e| e.to_string())?;
    }

    let start = std::time::Instant::now();
    let say = |s: String| eprintln!("{s}");
    if a.link {
        // No use reading a disk where nothing can be done.
        roots.retain(|r| {
            let (can, fs) = link::can(r);
            if can == link::Can::Nothing {
                say(format!("{}: skipped, this disk ({fs}) cannot link files.", show(r)));
            }
            can != link::Can::Nothing
        });
        if roots.is_empty() {
            return Ok(false);
        }
    }
    say("Reading folders...".into());
    let w = walk::walk(&roots, &filter, a.everything);
    say(format!("{} matching files.", w.files));
    let mut disks = Disks::new();
    let mut usable = |dev: u64, p: &Path| {
        let can = link::can(p).0;
        disks.insert(dev, can);
        can != link::Can::Nothing
    };
    let usable: Option<&mut dyn FnMut(u64, &Path) -> bool> = if a.link { Some(&mut usable) } else { None };
    let found = find::find(w.same_size(), a.quick, a.cloud, usable, &say);

    let mut out = BufWriter::new(io::stdout().lock());
    let mut t = Tally::default();
    let mut report = || -> io::Result<()> {
        for g in &found.groups {
            if a.link {
                link_group(&mut out, g, a, &disks, &mut t)?;
            } else {
                group(&mut out, g, a, (&keep_in, &delete_in), &mut t)?;
            }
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
    if a.link {
        if t.shared > 0 {
            say(format!("{} of them share their space already.", t.shared));
        }
        say(if a.go {
            format!("Linked {} files, {} freed.", t.names, human(t.bytes))
        } else {
            format!("Would link {} files and free {}. Nothing was changed; add --go to do it.", t.names, human(t.bytes))
        });
    } else if a.go {
        say(format!("Removed {} files, {}.", t.names, human(t.bytes)));
        if t.names > t.deleted {
            say("The space comes back when you empty the Trash.".into());
        }
        if t.deleted > 0 {
            say(format!("{} were deleted for good, because their disk has no Trash.", t.deleted));
        }
    } else if deciding(a) {
        say(format!("Would remove {} files, {}. Nothing was changed; add --go to do it.", t.names, human(t.bytes)));
    }
    for (n, what) in [
        (t.problems, "files left alone, see the list"),
        (w.skipped, "folders skipped (apps, libraries, system folders, Trash; see --everything)"),
        (found.unusable, "files skipped because their disk cannot link"),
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

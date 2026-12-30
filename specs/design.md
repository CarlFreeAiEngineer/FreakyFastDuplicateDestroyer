# Design

## Finding duplicates, cheapest test first

1. **Read the folders** (`src/walk.rs`) on all processor cores with the system's bulk folder calls (`src/mac.rs`, `src/linux.rs`, `src/windows.rs`, copied from FreakyFastFileFinder's files of the same names). The filters are applied here. Links to other places are never followed.
2. **Size.** A file whose size no other file shares is dropped without being opened.
3. **Samples** (`src/find.rs`). The first and last 16K and three 4K pieces from between are fingerprinted with BLAKE3. Files up to 64K are read whole, so they are finished here.
4. **Every byte.** What still matches is read in full and fingerprinted. `--quick` skips this. It matters for disk images, databases and unfinished downloads, which can share size, start and end and still differ.

F4's saved index is not used: it can be out of date, it would tie this program to F4's file format, and reading the folders is a small part of the time.

## What protects your files

- Hard links (several names for one file) count as one file. They are kept or removed together, and the space is counted only when the last name goes.
- exFAT, FAT and some network disks have no real file numbers. Two names are taken for one file only if the disk says the file has several names and size and date agree too.
- Just before a file goes, it and the copy that stays are checked again: same file number, size and date as when they were compared. If not, it is left alone.
- Two "different" disks showing the same file number and date are taken for one disk reached two ways (a network folder mounted twice), and the file is left alone.
- `src/skip.rs` lists the folders left out. `._name` files (where macOS keeps extra details of `name` on exFAT, FAT and network disks), `.DS_Store`, `Thumbs.db` and `desktop.ini` are never touched, even with `--everything`.
- Files whose content is only in the cloud are skipped, because reading them downloads them; `--cloud` includes them. They are recognized on macOS and Windows.
- Empty files are ignored unless `--min-size 0` is given.

Only the content is compared. Finder tags, comments and other extra details of a removed copy go with it.

On APFS, copies made in Finder already share their space, so removing one may free less than the program says.

## Linking (`src/link.rs`)

`--link` compares files only with others on the same disk, so a file with no match there is never opened. The oldest copy is the one the others are linked to.

- **What a disk can do:** macOS and Windows say so themselves. Linux goes by the kind of file system; for XFS and unknown ones it tries a clone and falls back to a hard link if the disk does not support it.
- **Clone on Linux:** `FIDEDUPERANGE`. The kernel compares the bytes itself, and the file stays the same file with its dates, permissions and names.
- **Clone on macOS:** `clonefile` under a temporary name, then the replaced copy's own dates (changed and created), permissions and tags are put on it, then one rename into place. Files macOS keeps compressed are left alone.
- **Clone on Windows (ReFS):** block cloning into a temporary file, which is compared with the original before `ReplaceFileW` puts it in place.
- **Hard link:** a link under a temporary name, then one rename. Files whose owner or permissions differ are left alone, because a hard link has only one set and joining them could change who may read a file. The names all get the oldest copy's date.
- Files with another name outside the search are left alone when they would have to be replaced: no space would come back.
- Copies that share their space already (or take none, as tiny Btrfs files do) are recognized (clone number on macOS, place on disk on Linux and Windows) and not counted.
- Stopping the program at the wrong instant can leave a hidden `.f2d2-NUMBER.tmp` beside a file. It is safe to delete.
- Btrfs subvolumes and APFS volumes count as separate disks.

## The Trash (`src/trash.rs`)

Our own code, because the Rust `trash` library is marked unmaintained. macOS: `NSFileManager`. Linux: the freedesktop.org rules, the home Trash or one at the top of the file's disk. Windows: `IFileOperation`; whether the file was recycled or deleted for good is told by counting the Recycle Bin before and after.

## Speed

MacBook with M1 Pro (10 cores), built-in disk, Dec 30, 2026:

| Search | Files matching | Time |
|---|---|---|
| Whole home folder, `--quick` | 532,446 | 22 to 24 s |
| Home folder, images and audio, every byte checked | 27,945 | 4.5 s |
| Home folder, 1 to 20 MB, every byte checked (5.9 GB read) | 6,234 | 5.5 s |
| One folder, `--quick`, read shortly before | 186,885 | 4.0 s |

In the last one, reading the folders took 0.4 s and opening 154,370 files for samples 3.3 s. Opening files is the limit, not computing; 24 threads instead of 10 gained a tenth.

## Tested

Every push runs `cargo test` on real Mac, Linux and Windows machines (`.github/workflows/test.yml`), including moving files to the Trash, and `--link` on APFS, ext4, Btrfs, XFS with and without clone support, NTFS and ReFS. The ReFS disk is a disk image on Windows Server.

By hand on macOS: the Trash on an exFAT disk image, hard links on HFS+, and that exFAT is skipped by `--link`.

Not tried: network folders, a disk with no Trash, and Windows on a personal computer (only on the test machines).

## Downloads

The Linux program (built with musl, so it needs nothing installed) and the Windows one come from that same test run, so what is offered is what was tested. The Mac one is built for Intel and Apple chips by `uv run tools/mac_release.py`, signed and checked by Apple. All three are served from FreakyFastFileFinder.com/files/.

# Design

## Finding duplicates, cheapest test first

1. **Read the folders** (`src/walk.rs`) on all processor cores with the system's bulk folder calls (`src/mac.rs`, `src/linux.rs`, `src/windows.rs`, copied from FreakyFastFileFinder's files of the same names). The filters are applied here. Links to other places are never followed.
2. **Size.** A file whose size no other file shares is dropped without being opened.
3. **Samples** (`src/find.rs`). The first and last 16K and three 4K pieces from between are fingerprinted with BLAKE3. Files up to 64K are read whole, so they are finished here.
4. **Every byte.** What still matches is read in full and fingerprinted. `--quick` skips this. It matters for disk images, databases and unfinished downloads, which can share size, start and end and still differ.

F4's saved index is not used: it can be out of date, it would tie this program to F4's file format, and reading the folders is a small part of the time.

## What protects your files

- Hard links (several names for one file) count as one file. They are kept or removed together, and the space is counted only when the last name goes.
- Just before a file goes, it and the copy that stays are checked again: same file number, size and date as when they were compared. If not, it is left alone.
- Two "different" disks showing the same file number and date are taken for one disk reached two ways (a network folder mounted twice), and the file is left alone.
- `src/skip.rs` lists the folders left out. `._name` files (where macOS keeps extra details of `name` on exFAT, FAT and network disks), `.DS_Store`, `Thumbs.db` and `desktop.ini` are never touched, even with `--everything`.
- Files whose content is only in the cloud are skipped, because reading them downloads them; `--cloud` includes them. They are recognized on macOS and Windows.
- Empty files are ignored unless `--min-size 0` is given.

Only the content is compared. Finder tags, comments and other extra details of a removed copy go with it.

On APFS, copies made in Finder already share their space, so removing one may free less than the program says.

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

`cargo test` on macOS and on Linux (Debian VM), including the Linux Trash. By hand on macOS: the Trash on the built-in disk and on an exFAT disk image. **Windows: it compiles, but has never been run** (Dec 30, 2026). Not tried: network folders, a disk with no Trash.

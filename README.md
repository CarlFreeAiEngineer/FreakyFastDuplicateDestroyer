# F2D2: Freaky Fast Duplicate Destroyer

Finds files with the same content, wherever they are and whatever they are called, and moves the extra copies to the Trash. For macOS, Windows and Linux, written in Rust. The sister project of [FreakyFastFileFinder](https://github.com/freeideas/FreakyFastFileFinder) (F4), whose fast folder readers it uses.

It is a command for now. A page with buttons, like F4's, comes next.

## Use

```
cargo build --release                                  # the program is target/release/f2d2

f2d2 ~/Pictures                                        # list the duplicates, change nothing
f2d2 ~/Media --type audio,video --min-size 10M         # only big audio and video files
f2d2 ~/Pictures --regex '^IMG_' --delete longer-path   # show what would go
f2d2 ~/Pictures --regex '^IMG_' --delete longer-path --go    # do it
f2d2 ~/Downloads --keep-in ~/Archive --go              # what the archive already has leaves Downloads
```

- **Which files:** `--type` (audio, video, image, document, archive), `--ext jpg,png`, `--regex` (on the file name), `--min-size`, `--max-size`.
- **Which copies go:** `--delete longer-path`, `shorter-path`, `newer` or `older`. When two are equal, the older file stays. `--keep-in FOLDER` protects every copy in that folder and removes the ones elsewhere.
- **`--go`** does it. Without it nothing changes.

`f2d2 --help` lists the rest.

## Rules

- At least one copy of every file always stays.
- Files go to the Trash (Recycle Bin on Windows). A disk that has none, such as many USB sticks and network folders, gets a real delete, and the list says `deleted` instead of `trashed`.
- Files are compared byte for byte (by fingerprint) before anything goes, unless `--quick` is given.
- F2D2 has not been run on Windows yet, only compiled for it.
- Skipped unless `--everything` is given or the folder is named: apps, photo libraries, `.git`, `node_modules`, system folders. Programs need their duplicates. The Trash is never searched.

## Detail

- [specs/design.md](specs/design.md): how duplicates are found, what protects your files, speed measurements, and what has been tested.

## License

MIT, see [LICENSE](LICENSE).

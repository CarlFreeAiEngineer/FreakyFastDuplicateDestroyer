# F2D2: Freaky Fast Duplicate Destroyer

**You have that photo. You have it again in "Old laptop". And again in "New Folder (2)".**

Every disk ends up like this. You copied the phone "just to be safe". You backed up the backup. You downloaded the same PDF four times because finding it was harder than fetching it again. Now the disk is full, and the only thing worse than the mess is the thought of sorting it out by hand.

F2D2 finds every file you have twice, whatever it is called and wherever it is hiding. Then it does what you choose: throws the extra copies in the Trash, or keeps them all and makes them **share the same space**.

It read 5.9 GB of likely duplicates, every byte, and had the answer in 5.5 seconds.

```
$ f2d2 ~/Photos --delete longer-path

2 copies, 202.2 MB each
  keep          /Users/you/Photos/2019/Beach/waves.mov
  would delete  /Users/you/Photos/Old laptop/Desktop/waves (1).mov

3 copies, 4.6 MB each
  keep          /Users/you/Photos/2019/Beach/IMG_2041.jpg
  would delete  /Users/you/Photos/Old laptop/Desktop/New Folder (2)/IMG_2041 copy.jpg
  would delete  /Users/you/Photos/USB stick backup/sunset FINAL.jpg

3 extra copies of 2 files, 211.3 MB in all. 0.1 seconds.
Would remove 3 files, 211.3 MB. Nothing was changed; add --go to do it.
```

See the last line. **It is a destroyer with manners:** until you add `--go`, it only talks.

## Get it

| | |
|---|---|
| **Mac** (macOS 11 or later) | [F2D2-0.1.0-mac.zip](https://FreakyFastFileFinder.com/files/F2D2-0.1.0-mac.zip) |
| **Windows** (10 and 11) | [F2D2-0.1.0-windows.zip](https://FreakyFastFileFinder.com/files/F2D2-0.1.0-windows.zip) |
| **Linux** (Intel or AMD, 64-bit) | [F2D2-0.1.0-linux.tar.gz](https://FreakyFastFileFinder.com/files/F2D2-0.1.0-linux.tar.gz) |

One small program, free, no installer, no account, never connects to the internet. Unpack it and run it in a terminal: `./f2d2 --help`. The Mac one is signed and checked by Apple. The Windows one is not signed yet, so Windows may warn about it.

Or build it with [Rust](https://rustup.rs): `cargo build --release`, and the program is `target/release/f2d2`.

F2D2 is a command for now. A page with buttons comes next.

## Things to say to it

```
f2d2 ~/Pictures                                     what do I have twice?
f2d2 ~/Media --type audio,video --min-size 10M      only the big stuff
f2d2 ~/Pictures --regex "^IMG_" --delete newer      only camera names, keep the oldest
f2d2 ~/Downloads --keep-in ~/Archive                what the Archive has can leave Downloads
f2d2 ~/Music --delete-in Backups                    the copies in any "Backups" folder go first
f2d2 ~/Projects --link                              delete nothing, share the space
```

All of these only show what would happen. Add `--go` when you like what you see.

- **Which files:** `--type` (audio, video, image, document, archive), `--ext jpg,png`, `--regex` on the file name, `--min-size`, `--max-size`.
- **Which copy goes:** `--delete longer-path`, `shorter-path`, `newer` or `older`. In a tie the older file stays.
- **Which folder you trust:** `--keep-in FOLDER` protects every copy there and removes the others.
- **Which folder you do not:** `--delete-in FOLDER` removes copies there when there is one elsewhere. A plain name means every folder with that name.

## Have your copies and the space too

Sometimes every copy is there for a reason. `--link` leaves each file exactly where it is and gives back the space:

| Disk | What happens | If you change one copy later |
|---|---|---|
| APFS (Macs), Btrfs, ReFS, most XFS | They become clones | The others stay as they were |
| NTFS (most Windows), ext4, HFS+ | They become hard links, one file with several names | **All of them change** |
| exFAT, FAT | Nothing, the disk cannot do it | |

The list says which one you get before anything happens. On the second kind, use it for things that never change, such as photos, music and films.

## Why it is freaky fast

Most files are ruled out without being opened: if nothing else has the same size, it has no twin. The rest get a quick look at the start, the end and three spots in between. Only files that still match are read in full, on all processor cores.

| Searched on a MacBook (M1 Pro) | Files | Time |
|---|---|---|
| Every file in a home folder, quick look only (`--quick`) | 532,446 | 22 to 24 s |
| Its images and audio, every byte checked | 27,945 | 4.5 s |
| Its files of 1 to 20 MB, every byte checked (5.9 GB) | 6,234 | 5.5 s |

## Why you can trust something called a destroyer

- **One copy always stays.** Always.
- **Every byte is checked** before anything goes, unless you ask for `--quick`. `--link` never skips it.
- **It uses the Trash** or Recycle Bin. Where a disk has none, as with many USB sticks and network folders, the file is deleted for good, and the list says `deleted` instead of `trashed`.
- **It looks again at the last moment.** If a file changed since it was compared, it is left alone.
- **It knows what not to touch.** Apps, photo libraries, `.git`, `node_modules` and system folders need their duplicates, so they are skipped unless you say `--everything`.
- **Every change is tested** on real Mac, Windows and Linux machines, on six kinds of disk.

What it has not met yet: network folders, and many people's computers. It is new (December 2026). Look at the list before you say `--go`.

## The family

F2D2 is the sister of [**F4, the Freaky Fast File Finder**](https://FreakyFastFileFinder.com), which finds any file on your computer before you finish typing its name. F2D2 borrowed its fast way of reading folders.

How it works inside, and what protects your files: [specs/design.md](specs/design.md).

## Like it?

If F2D2 gave you some space back, a star helps other people find it.

MIT license: use it, change it, share it, sell it. See [LICENSE](LICENSE).

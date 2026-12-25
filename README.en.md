# DiskCleaner

[한국어](README.md) | **English**

DiskCleaner finds the build output, caches, temporary files and duplicate files that fill up a disk, and cleans them up. It runs on Windows and macOS as a single executable with no installer.

The full guide is in the [user manual](docs/manual.en.md).

![DiskCleaner — folder sizes](docs/images/sizes.png)

## ⚠️ Read this before you use it

> [!CAUTION]
> **DiskCleaner deletes files. A file deleted by mistake may be gone for good.**
> The program checks many things, but you make the final decision. Take your time and read the list before you delete anything.

**The recommended way is "send to the Recycle Bin, check, then empty it".**

1. In the confirmation dialog choose **"Send to Recycle Bin"** (the default). "Delete permanently" cannot be undone; use it only when you must.
2. Keep working as usual for a few days. Make sure your projects still build and your programs still run.
3. When nothing is missing, open the Recycle Bin, look through it once more, and empty it. Disk space is freed only when the bin is emptied.

Also:

- **Read the path and the reason of each item before deleting.** Do not select folders you do not recognize. Click a folder name to open it in the file manager.
- **Select items marked ⚠ or "Check" only after checking them yourself.** At first, use "Select recommended" only.
- **For duplicates, check in every group that the file marked as the original is the right one.** The guess can be wrong.
- **Keep your own rules narrow.** A broad rule lists folders you need.
- **USB sticks and network drives have no Recycle Bin.** Only permanent deletion is possible there, so be extra careful.
- **Back up important data first.** This program is not a backup tool.

The program comes with no warranty. You are responsible for any data loss.

## Download

Get `DiskCleaner.exe` from the [latest release](https://github.com/civilian7/DiskCleaner/releases/latest) and run it. When a new version is out, the product name at the top of the window blinks; click it to update in place.

The executable is not code-signed, so Windows may show a warning the first time you run it. There is no macOS binary yet; build it from source as described below.

## Features

- **Folder sizes**: usage per drive and folder as a donut chart or a heat map. The list sorts by name, date or size.
- **Cleanup**: finds build output and caches left by developer tools and AI agents (Rust `target`, `node_modules`, Gradle, Xcode, Android, Delphi and more), temporary files, crash dumps and large files.
- **Duplicates**: finds files with identical content, and files with similar names such as `report-final` or `report (2)`. Instead of deleting, it can merge copies into hard links so you get the space back and keep every path.
- **Git compaction**: finds the Git repositories on your drives and runs `git gc` on the ones you pick.
- **Empty the Recycle Bin**, and a shortcut to Windows Disk Cleanup.
- **Your own rules**: add folders to clean or to exclude, with conditions such as "only inside a Git repository".
- Korean and English, light and dark themes.

## What it checks before deleting

The design rule is that deleting the wrong thing is worse than failing to delete.

- A scan only looks. It never deletes anything.
- Only items that are certainly safe are marked "Recommended"; everything else is "Review". Items that cannot be brought back carry a ⚠ mark.
- The default is to send items to the Recycle Bin. Permanent deletion needs a second click within 10 seconds.
- It refuses to delete a folder that changed after the scan, a folder with a running program inside, and anything behind a junction or symbolic link.
- System folders such as `Windows` and `Program Files`, and the inside of `.git`, are never scanned.
- Network drives are shown for size only and cannot be cleaned.

## Technology

| Item | Details |
|---|---|
| Language | Rust. A single executable with no runtime or installer |
| UI | [egui](https://github.com/emilk/egui) / eframe (OpenGL). The window frame, charts and cards are drawn by the app |
| Scanning | Folders are read in parallel; the thread count follows the CPU cores and the kind of disk |
| Deleting | The Recycle Bin goes through the operating system (`trash` crate). Right before deleting, each item is checked again for changes since the scan |
| Disk info | Storage API and PowerShell on Windows, `diskutil` on macOS. No administrator rights are used |
| Rules and settings | Stored in plain text files you can read and edit (TOML for rules, `key=value` for settings) |
| Updates | Downloaded from GitHub releases and replaced after the SHA-256 hash is verified (`crates/ghupdate`) |

Nothing is sent to an outside server. The network is used only to check for and download a new version.

## Build

You need Rust.

```
cargo build --release
```

The executable is written to `target/release/DiskCleaner.exe` (`target/release/DiskCleaner` on macOS).

## Settings

Settings and your rules are stored in `%APPDATA%\DiskCleaner` on Windows and `~/Library/Application Support/DiskCleaner` on macOS.

## Update crate

The self-update code (GitHub releases) lives in [`crates/ghupdate`](crates/ghupdate) so that other programs can reuse it.

## Sponsor

DiskCleaner is free and open source. If it helps you, consider sponsoring it. Sponsorship goes into testing, fixing and adding new cleanup rules.

[♥ Sponsor on GitHub Sponsors](https://github.com/sponsors/civilian7) · [Sponsors](https://github.com/civilian7#후원해-주신-분들--sponsors)

## License

[MIT](LICENSE)

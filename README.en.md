# DiskCleaner

[한국어](README.md) | **English**

DiskCleaner finds the build output, caches, temporary files and duplicate files that fill up a disk, and cleans them up. It runs on Windows and macOS as a single executable with no installer.

The full guide is in the [user manual](docs/manual.md) (Korean only for now).

## Download

Get the file for your system from the [latest release](https://github.com/civilian7/DiskCleaner/releases/latest) and run it. When a new version is out, the product name at the top of the window blinks; click it to update in place.

| System | File |
|---|---|
| Windows | `DiskCleaner.exe` |
| macOS (Apple Silicon) | `DiskCleaner-macos-arm64` |

The executable is not code-signed, so Windows may show a warning the first time you run it.

On macOS, make the file executable and clear the quarantine flag before running it. There is no Intel Mac binary; build it from source as described below.

```
chmod +x DiskCleaner-macos-arm64
xattr -d com.apple.quarantine DiskCleaner-macos-arm64
./DiskCleaner-macos-arm64
```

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

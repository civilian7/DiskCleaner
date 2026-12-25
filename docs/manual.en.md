# DiskCleaner User Manual

[한국어](manual.md) | **English**

This manual describes DiskCleaner 1.1. Screen names are written in "quotes" and buttons in [brackets]. Drive details and some paths in the screenshots are blurred. The screenshots show the Korean interface; to switch languages, click the language icon (가A) at the top right.

> [!CAUTION]
> DiskCleaner deletes files. Send things to the Recycle Bin, keep working for a few days, and empty the bin only after you are sure nothing is missing.

## Contents

1. [Getting started](#1-getting-started)
2. [The window](#2-the-window)
3. [Folder sizes](#3-folder-sizes)
4. [Cleanup](#4-cleanup)
5. [Duplicates](#5-duplicates)
6. [Git](#6-git)
7. [Empty Recycle Bin and Windows Disk Cleanup](#7-empty-recycle-bin-and-windows-disk-cleanup)
8. [Settings and your own rules](#8-settings-and-your-own-rules)
9. [Updates](#9-updates)
10. [Safety checks](#10-safety-checks)
11. [Questions and answers](#11-questions-and-answers)
12. [Command line and settings files](#12-command-line-and-settings-files)

---

## 1. Getting started

### Installing

There is no installer. Download `DiskCleaner.exe` from the [release page](https://github.com/civilian7/DiskCleaner/releases/latest), put it in any folder and run it. The updater replaces the executable in place, so a folder in your user profile or a tools folder works better than a place like `Program Files` that needs write permission.

The executable is not code-signed, so Windows may show a "Windows protected your PC" warning the first time. Click [More info], then [Run anyway].

### The first five minutes

1. Pick a drive on the left. The first drive is selected when the program starts, and the "Folder sizes" tab shows what uses the space.
2. On the "Cleanup" tab click [Scan]. A scan only looks; it deletes nothing.
3. When the scan ends click [Select recommended]. Only the items judged safe to delete are selected.
4. Click [Clean selected] and choose how to delete in the dialog. Start with the default, "Move to Recycle Bin".

Items marked "Check" are ones the program could not decide about. Read the reason and choose for yourself.

---

## 2. The window

| Where | What |
|---|---|
| Top bar | Product name and version, [Empty Recycle Bin], [Windows Disk Cleanup], language (가A), theme (sun / moon) |
| Left | Drive cards: free space, usage, disk type and health, temperature, date of the last cleanup |
| Middle | Five tabs: "Folder sizes", "Cleanup", "Duplicates", "Git", "Settings" |
| Bottom bar | Progress and results, "Sponsor" link (GitHub Sponsors), link to the GitHub repository |

### Drive cards

- When a drive fills up it is marked "Warning", then "Risky", and the chart changes color.
- The health mark (Healthy, Warning, Unhealthy) is what the disk itself reports.
- The temperature is next to the disk model (Windows). Its color goes from blue through green and orange to red as the disk gets hotter. Devices that do not report a temperature, such as USB sticks, show nothing.
- Network drives are marked "cannot clean". You can see their sizes, but they are not scanned or cleaned.
- When you plug in or remove a removable disk such as a USB stick, the list changes by itself. If you remove the drive you are looking at, the program moves to the first drive.
- The refresh icon at the top reads the drive list, sizes and temperatures again.

---

## 3. Folder sizes

Pick a drive to see how much space each folder takes.

![Folder sizes](images/sizes.png)

- **Going in**: click a folder in the list or a slice of the chart to open it. The up arrow goes one level up.
- **Sorting**: click "Name", "Date" or "Size" above the list. Click again to reverse the order. The pie chart is always drawn largest first, whatever the list order.
- **Date**: the date of the most recently changed file inside the folder. Folders untouched for more than a year have a darker date.
- **(files directly in this folder)**: the total of the files that sit in the folder itself, not in a subfolder. It is always the first row.
- **Heatmap**: the icon at the top right switches between the pie chart and a heatmap, which shows size as area.
- **Right-click**: Show in Explorer, Copy path, "Add as clean target…", "Exclude from scan".

Large folders take time to measure. Meanwhile "Measuring… N folders left" floats at the bottom and the numbers keep updating.

---

## 4. Cleanup

### Scanning

[Scan] looks through the whole selected drive for things that can be cleaned. Click [Stop] to end early and see what was found so far.

![Cleanup](images/clean.png)

The "Large files" choice next to it sets what counts as a large file (100 MB, 500 MB, 1 GB, 5 GB).

### Kinds of items

| Group | Examples |
|---|---|
| Build output · caches | Rust `target`, .NET `obj`, Gradle caches, Xcode DerivedData, Python `__pycache__` |
| Packages (must be downloaded again) | `node_modules`, Python virtual environments, Maven and NuGet stores |
| Temp files · dumps | Old files in temp folders, crash dumps, working files of AI agents |
| Recycle Bin | What is in the Recycle Bin |
| Large files (for reference) | Files above the size you set. Virtual disks are "Locked" and cannot be deleted |

### Reading the verdict

- **Recommended**: the item will be created again when needed and is not in use now.
- **Check**: it can be deleted, but you will have to download or build it again. Read the reason and decide.
- **⚠ Risky**: hard to undo, in use, or possibly your own data. Edit history, session records and emulator devices are here.
- **Locked**: this program will not delete it.

A folder that qualifies as "Recommended" but changed recently is left out, with the note "changed recently — may be in use, so not recommended". The period is set in "Settings" (24 hours by default).

### Selecting

| Button | What it does |
|---|---|
| [Select recommended] | Selects the recommended items and shows only those |
| [Select "Check"] | Selects the "Check" items and shows only those |
| [Clear all] | Clears the selection and shows the whole list again |
| [Select all] in a group | The first click selects everything except risky items. A second click includes the risky ones |
| Header checkbox | Selects everything now shown, except risky items |

If selected items are hidden by the filter, the program tells you how many. Click a column header to sort by size, modified date or verdict. Click a path to open its location in Explorer. Paths longer than the column are shortened with "…" in the middle; hover to see the full path.

### Cleaning

[Clean selected] opens a confirmation dialog.

- **Move to Recycle Bin** (default): can be restored. Space is freed only when the bin is emptied.
- **Delete permanently**: frees space at once and cannot be undone. Pressing the button starts a 10-second countdown; the files are deleted only if you press it again within that time.

Some cases ask for more.

- To delete risky items permanently you must tick "I checked that the files at the deleted paths are not needed."
- If you select 10 or more "Check" items, the dialog lists how many and how much per reason and asks for a separate tick.

When it finishes, the bottom bar shows the space freed and the number of items that could not be deleted. Each of those items shows why.

---

## 5. Duplicates

On the "Duplicates" tab click [Find duplicates]. There are two ways to search.

- **Same content**: finds files whose content is exactly the same. Only files of equal size are compared.
- **Similar names**: finds files whose names carry a version mark, such as `report`, `report-final`, `report (2)`. Their content may differ, so always check them yourself.

The minimum size lets you skip small files (1 MB by default).

![Duplicates](images/dupes.png)

### Choosing the original

Results come in groups. In each group one file is guessed to be the original and marked "Original". To keep a different file, click its mark. One file always remains in every group.

[Auto select] keeps the oldest file in each group and selects the rest.

### Ways to clean

| Mode | Result |
|---|---|
| Merge into hard links (recommended) | Every path stays, and the content is stored once. Only for files with the same content |
| Move to Recycle Bin | Keeps the original and sends the rest to the Recycle Bin |
| Delete permanently | Keeps the original and deletes the rest. Needs two presses within 10 seconds |

Files merged into hard links share one content. Editing one changes the others too. For that reason copies in backup folders (`backup`, `백업`, `보관`, `archive`, `bak`) are not merged.

### Exceptions

[Exceptions] sets the files and folders that are never treated as duplicates. You can also right-click a folder in the list and choose "Exclude this folder". [Defaults] restores the initial rules; nothing changes until you click [Save].

---

## 6. Git

Runs `git gc` on many repositories at once to shrink their `.git` folders. Git must be installed.

1. [Find repositories] looks for Git repositories on every local drive.
2. The list shows the size of each repository and the expected saving. The estimate is half of the part that is not packed yet.
3. Select the repositories and click [Compact selected].

"Aggressive" runs `git gc --aggressive`. It saves more and takes longer. Repositories in use by another Git process are skipped. [Stop] finishes the repository in progress and then stops.

Compacting does not change your commits or your working files.

![Git](images/git.png)

---

## 7. Empty Recycle Bin and Windows Disk Cleanup

Both are in the top bar.

- **[Empty Recycle Bin]**: empties the Recycle Bin of every drive. The dialog shows the number of items and their size, and [Open Recycle Bin] lets you look first. The button must be pressed twice within 10 seconds.
- **[Windows Disk Cleanup]**: things that Windows manages, such as update files and the previous Windows (`Windows.old`), are not deleted by this program. The button opens the Windows tool for them.

---

## 8. Settings and your own rules

The "Settings" tab has general settings and the rules used for verdicts.

![Settings](images/settings.png)

### General

| Setting | Meaning | Default |
|---|---|---|
| Language | 한국어, English | 한국어 |
| Theme | System, Light, Dark | System |
| Delete mode | The mode selected first in the cleanup dialog | Move to Recycle Bin |
| Large file size | Files at or above this size are large files | 500 MB |
| Minimum duplicate size | Only files at or above this size are compared | 1 MB |
| Period | Folders changed within this time are not recommended | 24 hours |

### Rules

A table of what the program looks for and under what conditions, by group. Each group (Rust, Node, Python, Delphi, agents and so on) has a checkbox. Groups that are turned off are left out of the scan.

### Adding your own rule

Click "＋ Add my rule" under a group and fill in the form.

| Field | Meaning |
|---|---|
| Group | The group the rule belongs to. You can type a new group name |
| Kind | "Clean target" or "Exclude from scan" |
| Target | "Folder name" (a folder with that name anywhere) or "Fixed path" |
| File required next to it | For example `*.lumiproj, Cargo.toml`. Leave empty to match by folder name alone |
| Location | "Only inside a Git repository" applies the rule only when a parent folder has `.git` |
| Scope | 0 days removes the whole folder. 1 day or more removes only files unchanged for that long and keeps the folder |
| Recommended | Tick only if deleting is safe |
| Note | One line shown in the list |

Some rules cannot be saved. A whole drive, system and program folders, and folders of personal data such as Documents or Pictures cannot be clean targets.

Your rules come before built-in rules with the same name. For example, Delphi's `__history` is ⚠ Risky by default, but with the rule below it becomes "Recommended" inside projects managed with Git.

```toml
[[rule]]
group = 'Delphi'
kind = 'clean'
name = '__history'
days = 0
recommended = true
git = true
note = 'Delphi backup copies — safe to delete in a project managed with Git'
```

[Edit rules file] lets you edit all your rules as text inside the program. If the rules file has a line that cannot be read, no scan starts until you fix it. This keeps a misread rule from listing the wrong things.

---

## 9. Updates

When the program starts it checks GitHub once for the latest release. It sends no information.

If there is a new version, a card appears at the top right of the window and the product name blinks.

![Update card](images/update.png)

| Button | What it does |
|---|---|
| [Update] | Downloads the new executable, swaps it in and restarts the program |
| [Later] | Closes the card. Click the product name to open it again |
| [Skip] | Does not announce this version again |

The download is installed only if it matches the SHA-256 hash published with the release. You cannot update while a cleanup or compaction is running. If the folder of the executable is not writable, or on macOS, [Update] opens the release page instead.

An update always goes straight to the latest version, however old the installed one is.

---

## 10. Safety checks

The program is built on the principle that deleting the wrong thing is worse than failing to delete. Right before deleting, it checks the following again and leaves the item alone if any check fails.

| Check | If it fails |
|---|---|
| Has the folder's content or size changed since the scan? | "Not deleted: changed after the scan. Scan again" |
| Is a program inside the folder (exe, dll and so on) running? | Not deleted, with a note that a program inside is running |
| Is it a junction or a symbolic link? | The link is not followed |
| Is it outside the scanned folder? | "Outside the scanned folder — not deleted" |
| Can it go to the Recycle Bin? (USB and network drives, larger than the bin) | Not sent to the bin; you are told to choose "Delete permanently" |

Other rules it keeps:

- System folders at the top of a drive, such as `Windows` and `Program Files`, and the inside of `.git` are not scanned.
- Folders directly in your user folder or at the top of a drive are never judged by name alone.
- The window does not close while a cleanup, a duplicate cleanup, a Git compaction or emptying the Recycle Bin is running.
- When cleaning "Same content" duplicates, each file is compared with the one being kept once more right before it is deleted.

---

## 11. Questions and answers

**I deleted things, but the free space did not grow.**
Things sent to the Recycle Bin free space only when the bin is emptied. Use [Empty Recycle Bin] in the top bar.

**Is it safe to delete `node_modules`?**
`npm install` brings it back, so it is marked "Check". It will cause trouble if a dev server or tool is using it right now. Folders with a running program are skipped automatically, but it is safer to leave out projects you are working on.

**The scan does not start and reports a problem with the rules file.**
Fix the reported line in "Settings" with [Edit rules file].

**I want to keep a folder out of the scan.**
Right-click it in "Folder sizes" and choose "Exclude from scan", or add your own rule with the kind "Exclude from scan".

**Moving to the Recycle Bin does not work on a USB drive.**
Removable and network drives have no Recycle Bin. You have to choose "Delete permanently".

**Can I undo a merge into hard links?**
Not automatically. Copy the file to make a new, independent copy.

**The update fails.**
Check that you can write to the folder of the executable. You can also download the file from the release page and replace it yourself.

---

## 12. Command line and settings files

### Command line

| Command | What it does |
|---|---|
| `DiskCleaner.exe <folder>` | Opens with that folder selected |
| `DiskCleaner.exe --scan <folder>` | Scans without a window and prints the items separated by tabs (group, size, recommended or not, path, reason). Deletes nothing |
| `DiskCleaner.exe --dupes-list <folder>` | Prints the duplicate groups without a window. Deletes nothing |

### Settings files

They are in `%APPDATA%\DiskCleaner` on Windows and `~/Library/Application Support/DiskCleaner` on macOS. [Open settings folder] in "Settings" opens the folder.

| File | Content |
|---|---|
| `settings.txt` | General settings, last cleanup date per drive, skipped version, last window position and size |
| `rules.toml` | Your rules |
| `rules_off.txt` | Groups turned off |
| `groups.toml` | Groups you created |
| `dup_exclude.txt` | Duplicate exceptions |

Deleting this folder resets every setting.

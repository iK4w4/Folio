<p align="center">
  <img src="assets/icon.png" width="120" alt="Folio icon">
</p>

<h1 align="center">Folio — Portable Markdown Notes App for Windows</h1>

<p align="center">
  A portable notes app for Windows. Notes are plain Markdown files
  on disk — no account, no cloud, no lock-in. If the app ever goes
  away, your notes stay readable.
</p>

<p align="center">
  <a href="https://github.com/iK4w4/Folio/releases"><img align="absmiddle" src="https://badgen.net/github/tag/iK4w4/Folio?label=release&amp;color=8b5cf6&amp;cache=3600" alt="Release"></a>
  <img align="absmiddle" src="https://badgen.net/badge/platform/Windows%2010%20%2F%2011/333" alt="Platform">
  <img align="absmiddle" src="https://badgen.net/badge/built%20with/Rust/007ec6" alt="Built with Rust">
  <img align="absmiddle" src="https://badgen.net/badge/exe%20size/3.9%20MB/22c55e" alt="Exe size">
  <img align="absmiddle" src="https://badgen.net/badge/license/MIT/333" alt="License">
  <a href="https://github.com/iK4w4/Folio/actions/workflows/ci.yml"><img align="absmiddle" src="https://github.com/iK4w4/Folio/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
</p>

<p align="center">
  <a href="https://www.youtube.com/@iK4w4"><img align="absmiddle" src="https://badgen.net/badge/YouTube/%40iK4w4/FF0000?icon=youtube" alt="YouTube"></a>
  <a href="https://t.me/iK4w4"><img align="absmiddle" src="https://badgen.net/badge/Telegram/%40iK4w4/26A5E4?icon=telegram" alt="Telegram"></a>
  <a href="https://t.me/AskKawaBot"><img align="absmiddle" src="https://badgen.net/badge/Telegram%20Bot/%40AskKawaBot/26A5E4?icon=telegram" alt="Telegram Bot"></a>
</p>

## Screenshots

Screenshots may lag the current release.

<p align="center">
  <img src="screenshots/light-split.jpg?v=20261230g" alt="Folio in light mode with the golden Tangerine theme, editing and previewing a note side by side">
</p>

<p align="center"><em>Light split view, golden Tangerine theme — edit and preview side by side.</em></p>

<p align="center">
  <img src="screenshots/light-preview.jpg?v=20261230g" alt="Folio in light mode, reading a formatted note">
</p>

<p align="center"><em>Light preview — a formatted note, reading view.</em></p>

<p align="center">
  <img src="screenshots/preferences-appearance.jpg?v=20261230g" alt="Preferences, choosing one of the seventeen color palettes">
</p>

<p align="center"><em>Preferences — color palettes and appearance.</em></p>

## Download

Download `Folio.exe` from the
[Releases](https://github.com/iK4w4/Folio/releases) page and run it.
Windows 10 or 11. One portable file, no installer — put it in any
folder or on a USB drive. Everything it needs lives next to the exe.
GitHub lists the SHA-256 digest of the exe beside the asset, so
you can verify the download.

Or install it with winget (once the package is accepted):

```powershell
winget install iK4w4.Folio
```

A winget install keeps its data in `Documents\Folio` instead of
beside the exe (winget deletes its own folder on uninstall, and
your notes must not go with it), and updates with
`winget upgrade iK4w4.Folio` rather than the in-app installer.
`winget uninstall iK4w4.Folio` removes the program and leaves
`Documents\Folio` — notes, settings and backup — untouched.

## Features

| | |
|---|---|
| **No titles** | The first line is the note. Files are named from the date and first words, in any script |
| **Autosave** | Saves 500 ms after every keystroke, and right away on note switch or window close |
| **Undo** | Undo and redo survive autosave; saving never resets the stack |
| **Folders** | Real subfolders under `Notes/`. Drag a note onto a folder to move it |
| **Note actions** | Pin, move, duplicate, export, and trash from the note's right-click menu |
| **Search and sort** | Search over title and body with phrases, exclusions, and typo tolerance, plus `tag:`, `folder:`, `after:` and `before:` filters; sort by Created, Newest, Oldest, or A–Z. Persian and Arabic spelling variants match each other |
| **Quick switcher and commands** | Ctrl+O jumps to any note by part of its title or folder name, or runs a command by name |
| **Archive** | Archive a note to put it out of the list without deleting it. Archived notes are plain files in `Notes/Archive/` |
| **Daily note** | One command opens today's note, named by its date, or creates it |
| **Import** | Import a folder of `.md` and `.txt` files as notes. Duplicates are skipped and existing notes are never overwritten |
| **Pictures** | Paste a screenshot or drop a picture file onto the window; it is kept in `Notes/assets/` and linked in the note. Drop a `.md` or `.txt` file to import it |
| **Find and replace** | In the editor's find bar, with the same matching as search |
| **Previous versions** | Every note keeps earlier versions of itself, restorable from the note's menu |
| **HTML export** | Export one note or the whole collection as standalone HTML files in `Exports/` |
| **Settings** | Export your settings to a file, import them on another copy, or reset them to the defaults. The previous settings are kept, so an import or reset can be undone |
| **Crash recovery** | Work in progress is kept on disk as you type and offered back after a crash or power cut |
| **Live updates** | Notes changed on disk by another program appear right away; opening a note file launches Folio on that note |
| **Text encodings** | Notes saved as UTF-16 or in older text formats (Persian, Arabic, Western, Turkish, Hebrew, Russian) open with the right characters and convert to UTF-8 when saved |
| **Backup file** | `All Notes.txt` in the data folder holds the whole collection and is rewritten after every change. The previous copy is kept, and every backup carries an integrity check |
| **Themes** | Dark and Light mode, seventeen color palettes, twelve one-tap presets, an adjustable glass effect, zoom 90–150% |
| **Motion** | Dialogs, menus, cards, and panes fade and slide in. Follows the Windows "Show animations" setting |
| **Formatting toolbar** | Bold, italic, strikethrough, code, headings, lists, quote, link, image, divider |
| **Right-to-left text** | Persian, Arabic, and Hebrew notes shape and edit correctly, including mixed-direction lines |
| **One copy per folder** | Opening Folio again for the same data folder focuses the running window. Two portable copies in different folders can run at the same time, each with its own notes |
| **Updates** | Folio checks GitHub for a newer release on start and shows the release notes in About; installing is always your click, the download is verified against GitHub's SHA-256 digest, and the previous exe is kept until the new copy starts, so a failed update rolls back. A winget install updates with `winget upgrade iK4w4.Folio` instead. The check can be turned off in Preferences |
| **Private** | No account, no cloud, no tracking; the only network use is the optional update check against GitHub releases, which can be turned off in Preferences |

## Where your data lives

Portable: everything sits next to the exe. Winget: the same
files, minus the exe, sit in `Documents\Folio`. The layout:

```
Folio.exe
Notes/            your notes, plain .md files (folders are subfolders)
Notes/Archive/    archived notes, plain .md files like the rest
Notes/assets/     pictures pasted or dropped into notes
settings.json     theme, palette, zoom, font
settings.previous.json  the previous settings, restored if a save is cut off
pins.json         pinned notes
folders.json      folder list
trash.json        trash list
Trash/            deleted notes (restorable)
Drafts/           work-in-progress copies for crash recovery
drafts.json       the recovery list
History/          previous versions of your notes
Exports/          exported notes and backups
All Notes.txt     the whole collection, as one backup file
All Notes.previous.txt  the previous backup, kept in case the newest is lost
folio.log         written only when something goes wrong
folio.log.old     the previous log, kept when a new one starts
folio-window.txt  window size and position, restored on the next start
Folio.exe.old     the previous exe, kept only until an update starts cleanly
folio-startup-error.txt  appears only if the app could not start, with the reason
```

For a portable copy, a mirror of `All Notes.txt` is also kept in
`Documents\Folio`. A winget copy's data already lives there, so
there is no second mirror to keep. Preferences → Backup → Save a
backup copy writes a distinct copy file: to `Documents\Folio` for
a portable copy, to `Exports/` inside the data folder for a
winget copy (where Documents is already home).

Data an older winget copy kept beside its exe is copied into
`Documents\Folio` once, on the first start that finds it, and a
`.folio-migrated` marker there stops it ever running again — so a
note you later delete from Documents stays deleted.

## Security

Folio stores everything as plain files: beside the exe for a portable copy, in `Documents\Folio` for a winget install. Its only network use is checking GitHub for a newer release (Preferences, Backup can turn it off); installing an update is always your click — in-app for a portable copy, `winget upgrade iK4w4.Folio` for a winget one — and the download is verified against GitHub's SHA-256 digest before anything is replaced.
See [SECURITY.md](SECURITY.md) for how to report a vulnerability.

**Plain files means no encryption.** Your notes are readable by
anyone who can open the data folder; there is no password or lock.
Do not keep secrets in Folio unless the folder itself is protected.

**The backup lives with the notes.** `All Notes.txt` and its
previous copy protect against a bad save or a deleted note, not
against losing the folder or the disk. A portable copy also
mirrors the backup to `Documents\Folio`; a winget copy's data
already lives there, so keep a second copy somewhere else either
way.

Each note is capped at 32 MB of text. A larger file is shown read-only and left untouched.

## Build from source

You need Rust with the MSVC target and the Visual Studio Build Tools
(C++ linker). The pinned toolchain in `rust-toolchain.toml` installs
itself through rustup.

```powershell
cargo build --release --locked
```

Output: `target\x86_64-pc-windows-msvc\release\Folio.exe`.
Cross-compiling from Linux works with `cargo-xwin`:
`cargo xwin build --release --target x86_64-pc-windows-msvc`.

## Credits

Made by **iK4w4** —
[GitHub](https://github.com/iK4w4) ·
[YouTube](https://www.youtube.com/@iK4w4) ·
Telegram [@AskKawaBot](https://t.me/AskKawaBot)

## License

MIT — see [LICENSE](LICENSE).

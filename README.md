<p align="center">
  <img src="assets/icon.png" width="120" alt="Folio icon">
</p>

<h1 align="center">Folio</h1>

<p align="center">
  A small, fast, portable notes app for Windows.<br>
  Notes are plain Markdown files on disk — no accounts, no cloud, no lock-in.<br>
  If the app ever goes away, your notes stay readable.
</p>

<p align="center">
  <a href="https://github.com/iK4w4/Folio/releases"><img src="https://img.shields.io/github/v/release/iK4w4/Folio" alt="Release"></a>
  <img src="https://img.shields.io/badge/platform-Windows_10_%2F_11-333" alt="Platform">
  <img src="https://img.shields.io/badge/built_with-Rust-007ec6" alt="Built with">
  <img src="https://img.shields.io/badge/download_size-2.8_MB-brightgreen" alt="Download size">
  <img src="https://img.shields.io/badge/license-MIT-333" alt="License">
  <a href="https://github.com/iK4w4/Folio/actions/workflows/ci.yml"><img src="https://github.com/iK4w4/Folio/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
</p>

<p align="center">
  <a href="https://www.youtube.com/@iK4w4"><img src="https://img.shields.io/badge/YouTube-@iK4w4-FF0000?logo=youtube&logoColor=white" alt="YouTube"></a>
  <a href="https://t.me/iK4w4"><img src="https://img.shields.io/badge/Telegram-@iK4w4-26A5E4?logo=telegram&logoColor=white" alt="Telegram"></a>
  <a href="https://t.me/AskKawaBot"><img src="https://img.shields.io/badge/Telegram_Bot-@AskKawaBot-26A5E4?logo=telegram&logoColor=white" alt="Telegram Bot"></a>
</p>

## Screenshots

<p align="center">
  <img src="screenshots/dark-split.png" alt="Folio in dark mode, editing and previewing a note side by side">
</p>

<p align="center">
  <img src="screenshots/light-preview.png" alt="Folio in light mode, reading a formatted note">
</p>

<p align="center">
  <img src="screenshots/preferences-appearance.png" alt="Preferences, choosing one of the sixteen color palettes">
</p>

## Download

Get `Folio.exe` from the [Releases](https://github.com/iK4w4/Folio/releases)
page and run it. One portable file — drop it in any folder or on a
USB drive. Everything it needs lives next to the exe.

## Features

| | |
|---|---|
| **No titles** | The first line *is* the note — files are named from the date and first words (Persian, Arabic, Cyrillic, CJK, and Latin all work) |
| **Instant autosave** | Saves 500 ms after every keystroke, and right away on note switch or window close |
| **Undo that lasts** | Undo/redo survives autosave — saving never resets the stack |
| **Folders** | Real subfolders under `Notes/` — drag a note onto a folder to move it |
| **Right-click actions** | Pin, move, duplicate, export, and trash, all in the note's menu |
| **Search & sort** | Live search over title and body with phrase, exclusion, and typo-tolerant matching; sort by Created, Newest, Oldest, or A–Z |
| **Quick switcher** | Ctrl+O jumps to any note by part of its title or folder name |
| **Find & Replace** | In the editor's find bar, with the same forgiving matching as search |
| **Previous versions** | Every note keeps earlier versions of itself, restorable from the note's menu |
| **Crash recovery** | Work in progress is parked on disk as you type and offered back after a crash or power cut |
| **Live updates** | Notes changed on disk by another program appear right away; opening a note file launches Folio on that note |
| **Opens any encoding** | Notes saved as UTF-16 or in older text formats (Persian, Arabic, Western, Turkish, Hebrew, Russian) open with the right characters, and convert to UTF-8 when saved |
| **Backup file** | `All Notes.txt` next to the exe holds the whole collection, rewritten after every change — the previous copy is kept as `All Notes.previous.txt`, and every backup carries an integrity check |
| **Themes** | Dark and Light mode, sixteen color palettes, an adjustable glass effect, zoom 90–150% |
| **Gentle motion** | Dialogs, menus, cards and panes fade and slide in; follows Windows' "Show animations" setting and costs nothing when idle |
| **Formatting toolbar** | Bold, italic, strikethrough, code, headings, lists, quote, link, image, divider |
| **Single instance** | Opening Folio again focuses the running window instead of a second copy |
| **Fully offline** | No accounts, no cloud, no tracking, no network calls |

## Where your data lives

Everything sits next to the exe — the app is fully portable:

```
Folio.exe
Notes/            your notes, plain .md files (folders are subfolders)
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
folio.log         a plain log file, written only when something goes wrong
folio-startup-error.txt  appears only if the app could not start, with the reason
```

A copy of `All Notes.txt` is also kept in step in a `Folio` folder in your Documents, so a copy survives outside the app folder. Preferences → Backup can save a backup copy wherever you like.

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

## Security

Folio is fully offline and stores everything as plain files you
own. See [SECURITY.md](SECURITY.md) for how to report a vulnerability.

**Plain files means no encryption.** Your notes are readable by
anyone who can open the Folio folder — there is no password or lock.
Don't keep secrets in Folio unless the folder itself is protected
(a private user account, an encrypted drive).

**The backup lives in the same folder.** `All Notes.txt` (and its
previous copy) protect you against a bad save or a deleted note,
not against losing the folder or the disk. Copy the folder — or use
Preferences → Backup — to keep a second copy somewhere else.

Each note is capped at 4 MB of text, which is far beyond any real
note.

## Credits

Made by **iK4w4** —
[GitHub](https://github.com/iK4w4) ·
[YouTube](https://www.youtube.com/@iK4w4) ·
Telegram [@AskKawaBot](https://t.me/AskKawaBot)

## License

MIT — see [LICENSE](LICENSE).

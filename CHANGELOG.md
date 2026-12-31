# Changelog

All notable changes to Folio are documented here.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [2.3.7] - 2026-12-31

## What's different since 2.3.6

### Added
- **Safeguards across the library** — saving, drafts, Trash, backup, restore, import, export and update gained extra checks that keep the last good copy when something fails midway

### Changed
- **Exported HTML follows the text** — pages now use automatic text direction and no forced language, so right-to-left notes export correctly
- **Importing a folder named Archive** — it lands as "Archive (imported)" instead of merging into the built-in Archive
- **Search and word handling** — Arabic and Greek letter folding, quoted tag exclusion, folder filters and ZWNJ word boundaries behave as typed
- **Outside changes are noticed sooner** — the folder watcher rescans on startup and after reopening, and keeps file names exact

### Fixed
- **Unsaved text blocks destructive actions** — deleting a folder, trashing or moving notes now stops when a dirty note (including background ones) cannot be saved first, instead of discarding it
- **Drafts keep their identity** — draft bodies, guards and orphan adoption no longer collide, race registration, or clear against the wrong text, and a note is only called orphaned after its draft is really parked
- **Trash acts on what it named** — Empty Trash is pinned to the exact notes and contents counted in its dialog, permanent-delete cleanup waits while another folder's trashed copy claims the name, and folder deletion retags Trash records correctly
- **History stays with its note** — same-name collisions, moves and retags no longer steal or skip another note's revisions, and identical raw versions are recognised byte for byte
- **Outside and legacy edits are preserved** — a save that meets an outside or legacy-format version keeps those exact bytes in History, and cancels rather than transcoding over an original it could not preserve
- **Publishing never clobbers** — creating, importing, restoring and renaming publish with no-replace semantics, so a file planted at the target name in the gap is kept and the last copy is never removed before its replacement lands
- **Backup mirror stays current** — a Documents backup larger than a few kilobytes is recognised and refreshed, backup reads are bounded, and an unchanged backup is revalidated before it is trusted
- **Restore counts honestly** — the restore tally only counts notes that really left Trash, once each, and restore no longer reports success while notes are missing or copies differ from the verified snapshot
- **Settings recovery says when it failed** — a missing main settings file with a damaged previous copy is reported instead of silently resetting, and settings export reserves its destination safely
- **Import and migration fail closed** — unreadable entries, links and wrong file types stop the operation with a report instead of being skipped silently, and size budgets are only spent on files actually read
- **Export keeps its work** — a partial export is retained instead of deleted by name, and background dirty notes are flushed before exporting
- **Update checks stay safe** — redirect targets are revalidated, launch attempts and rollback names are reserved durably, the installed exe is verified against its digest with rollback on mismatch, and copy fallbacks are flushed to disk
- **Preview and editor details** — paragraph spacing, unclosed fences, malformed link domains, identical images, double-click word runs and replace-all limits behave correctly
- **Names that look alike are refused** — invisible spoofing characters in names are rejected and case-insensitive name identity matches the file system

## [2.3.6] - 2026-12-28

## What's different since 2.3.5

## What's different since 2.3.5

### Added
- **Closing with unsaved text** — when a note could be neither saved nor parked as a draft (a full disk fails both), closing now asks first and names the loss instead of exiting over a failure nobody would see

### Changed
- **Large libraries and huge notes stay fast** — opening an 11,000-note library dropped from about 545 ms to about 335 ms in local measurement, Find in a 10 MB note from about 200 ms to about 1 ms, and word counts for a 10 MB note from about 33 ms to about 17 ms, by sizing note reads up front, keying names without four allocations each, and folding plain-English text without per-character offset tables
- **Toasts stay readable** — a long message stays long enough to read and wraps in a small window instead of clipping mid-word after 2.6 seconds
- **Outside changes** — the folder watcher names the paths that changed, so Folio's own saves, drafts and backup writes no longer trigger a full library rescan (about 710 ms at 10,000 notes locally); anything it cannot vouch for still rescans
- **Import report** — a partial import names the first skipped files and why, and a destination folder that cannot be used skips the file with the reason said instead of landing it in the root under the wrong folder name
- **Delete Folder dialog** — the dialog counts the folder's notes, so what is being confirmed is plain

### Fixed
- **Keyboard reaches every action** — banner buttons (Restore, Retry, Dismiss), a card's Repair button and the empty state's button are Tab stops, Shift+F10 or the Menu key opens a folder's menu, Ctrl+Enter replaces all, and Esc leaves a cleared search for the list
- **Reading the preview** — arrows, Page Up/Down, Space and Home/End scroll the preview, and typing or formatting there no longer edits text nobody can see
- **Dialog buttons keep the keyboard** — with focus on Cancel in a rename dialog, Space presses it and arrows move between controls instead of editing the name invisibly
- **Small targets** — Repair, tag and tag-chip targets are at least 24 points tall, the smallest standard size
- **Outside edit during a save** — a note changed on disk between Folio reading it and publishing the save is now a conflict that keeps the outside text, instead of being silently overwritten
- **Planted files** — creating, importing and restoring from backup publish onto a free name only, so a file that appears at the chosen name in the gap is kept and the note lands under another name (or counts as already present on restore)
- **One Folio per folder** — launching through a junction, symlink or short-name alias of the data folder finds the copy already open instead of opening the same library twice
- **Confirmations act on what they named** — Empty Trash deletes only the notes counted in its dialog, Delete Forever only the note it named, Delete Folder refuses when the folder's notes drifted, and a draft restore carries its own identity
- **Crafted notes stay fast** — unterminated HTML tags, overlong link destinations and pasted-document search queries no longer make the preview or search re-scan the same text over and over
- **Long lists and big imports** — Enter in a long ordered list, importing into a large library and restoring a backup with many folders no longer slow down with the square of the size
- **Hostile files stay bounded** — malformed settings, backup and update data are refused or capped instead of being trusted, and import stops cleanly at its file limit with one report line

## [2.3.5] - 2026-12-28

## What's different since 2.3.4

### Added
- **Winget in the docs** — README and SECURITY now give the `winget install iK4w4.Folio` command, the Documents\Folio data folder, the `winget upgrade` update path and what uninstall keeps, beside the portable layout

### Changed
- **Winget migration runs once** — data beside a winget exe is copied to Documents\Folio a single time (known Folio files only, each landing atomically) and a `.folio-migrated` marker stops later launches resurrecting notes deleted from Documents; installs that already migrated get one last missing-only copy, then the marker
- **Dialogs open focused** — a dialog starts on a sensible control with the ring visible (Cancel on a danger confirm, the field in a form, the first content control in Preferences, Close/Done in informational dialogs) instead of no focus until the first Tab
- **Shortcuts dialog accuracy** — Ctrl+Tab is listed, plain Tab is scoped to outside the editor, and Delete is listed under the notes list with its Trash behaviour
- **Backup copy honesty** — Save a backup copy reports where the copy really came from, and a winget copy saves a distinct file to Exports instead of naming the primary backup as its own copy

### Fixed
- **Winget links and machine installs** — a launch resolving through Microsoft\WinGet\Links, and a machine-wide Program Files\WinGet\Packages install, are recognised as winget, so their data lives in Documents\Folio
- **Second winget launch** — the single-instance handover matches the running copy by its data folder, so opening a note file focuses the winget copy already open instead of failing to find its window
- **Window place under winget** — the remembered window position lives in the data folder, so uninstall no longer takes it and migration can carry it over
- **Importing a Folio folder** — importing a Folio data folder imports its live Notes with their folders, and skips and reports its Trash, Drafts, History and All Notes.txt backup instead of resurrecting them as live notes
- **Settings rotation** — saving unchanged settings no longer rotates the previous copy on every close, so the rescue generation keeps holding genuinely older settings
- **Draft restore dead ends** — Restore works from the Archive and Trash scopes and for archived, trashed or unreadable notes (the text returns as a new live note, the original untouched), and the banner is removed only when the save actually lands
- **Repair in Notes/Root** — a flagged note inside a hand-placed Notes/Root folder is found and repaired, including the duplicate copy beside a canonical root note, without taking the canonical note out of the list
- **Tab ring follows the list** — the keyboard ring on the list stop moves with arrow-key and search-Down selection instead of staying on the card Tab first landed on
- **Documents mirror under winget** — the backup mirror write is skipped when Documents\Folio already is the data folder, instead of writing the primary backup twice

## [2.3.4] - 2026-12-27

## What's different since 2.3.3

### Added
- **Winget installs** — a copy installed with winget keeps its notes and settings in Documents\Folio, so uninstalling with winget cannot delete them, and data an older winget copy left beside the exe is copied over once without overwriting anything

### Changed
- **Updating a winget copy** — the update button now points to `winget upgrade iK4w4.Folio` instead of swapping the exe inside winget's folder, so winget's version tracking stays correct

## [2.3.3] - 2026-12-26

## What's different since 2.3.2

### Changed
- **Large libraries open faster** — scanning 10,000 notes dropped from about 570 ms to about 440 ms in local measurement, by sorting on cached name keys and reading entry types from the directory listing instead of stat-ing every file
- **Typing in a huge note** — word and character counts for a 10 MB note recount in about half the time (about 55 ms to about 26 ms locally), so the footer keeps up with typing
- **HTML export of a huge note** — about 480 ms to about 285 ms locally for a 10 MB note, from bulk-copy escaping and not copying the note before parsing it
- **Typing in large notes** — word counts come from one scan instead of three, and the toolbar fence check is one pass instead of two
- **Text on tinted fills** — chosen buttons, tag chips, chosen cards, the quick switcher's active row, hovered menu rows and danger-ghost buttons are part of the contrast derivation, and the main text colour steps with the rest

### Fixed
- **Autosave while typing** — a long unbroken typing burst now saves at least every five seconds instead of only after a pause, so a crash cannot lose the whole burst
- **Restoring a draft** — the restored text is saved at once and the draft is cleared only when that save lands, instead of being cleared first and saved half a second later
- **Backup freshness** — notes changed outside Folio now mark the backup for rewrite, instead of leaving All Notes.txt stale until the next edit inside Folio
- **Backup safety** — accepting a smaller library scan is refused when the previous backup cannot be kept aside first, instead of proceeding with a single copy
- **Settings recovery** — a corrupt settings file no longer rotates over the previous copy recovery just used, so the rescue generation stays intact
- **File publishing** — replacing a file is one atomic swap on Windows, so a crash or failed publish never leaves the target deleted with the new content lost
- **Import limits** — dropped-file imports share the folder import size limit, and a file whose decoded text passes the note size limit is skipped instead of creating a note Folio cannot open
- **Oversized paste** — clipboard text past the note size limit is refused whole instead of hanging the paste
- **Linked pictures** — a dropped picture that is a link, and a linked assets folder, are refused instead of being followed outside the library
- **Network paths** — a launch path on a network share is refused before Windows is asked to reach that server
- **Crafted notes and settings** — a note full of unclosed tags no longer makes the preview crawl, and a settings file full of duplicate keys no longer stalls startup
- **Search folding** — Urdu heh forms, the Arabic decimal and thousands separators and percent sign, and one decomposing letter now fold to their common forms, so those spellings find each other
- **Paragraph direction** — direction now comes from the full bidi tables, so strong right-to-left marks and every right-to-left script count
- **IME composition** — keys and characters are left to the IME while a composition is open, instead of also acting in the app underneath it
- **Spell checking long lines** — chunks break at spaces instead of cutting a word in half and flagging both halves
- **Selected text in fields** — the selected words are drawn in the selection's own text colour, so they stay readable on the highlight in every palette
- **Editor highlights** — selection and find tints are capped per palette so the words under them stay readable, and the current find match keeps a ring where the cap levels it with the rest
- **Accent and danger buttons** — hover and press step away from the label colour instead of toward it, so the label never washes out
- **Right-to-left text** — long field text shifts the mirrored way so the caret stays in view, and overflowing labels keep their start instead of clipping it
- **Caret at a field edge** — the bar is clamped inside the field instead of half clipping away
- **Update line** — the status sits centred beside its buttons, stacks under them when narrow instead of wrapping clipped, and the check-for-updates description fits its row
- **Submenus** — a submenu caps to the larger side's space and never covers its parent menu at high zoom in a small window
- **Preferences nav** — narrow nav labels show only when the widest name fits its cell, so Appearance no longer clips
- **Graphics recovery** — a failed device rebuild after a driver reset or sleep is retried from the heartbeat instead of leaving a blank window until restart
- **Outside changes** — folder-change rescans wait for the burst to go quiet instead of running back-to-back, and a watcher that fails to start is logged and retried instead of silently never watching
- **Update check** — a check now has a total time limit, so a trickling connection cannot leave it busy for the whole session
- **Banners** — at most three show at once, so a stack of recovered-draft banners cannot push the editor off the window
- **Window place** — the final position is written when a move or resize ends, instead of being dropped inside the save debounce
- **Crafted notes** — a note made of repeated byte-order marks over an invalid byte no longer crashes the scan, and an entity-like sequence in a link no longer panics the preview
- **Dividers** — the plain border colour has a contrast floor, so divider lines stay visible in every palette
- **Small alignment** — the scrollbar thumb stays inside its track, the tooltip gap and view-pill shadow scale with zoom, menu top and bottom pads match, preset descriptions get their full height, dialog headers without a subtitle centre, the focus ring follows preset and mode corners, the field selection highlight grows with the font, the footer leaves no gap for a hidden save label, the editor header aligns with the sidebar, disabled icons are clearer, accent bars use the ring colour, field and preview borders draw inside their rects, and wide list markers are no longer clipped
- **Backup on reopen** — opening Folio now owes All Notes.txt a rewrite, so a backup left stale, deleted or corrupted while Folio was closed is regenerated instead of waiting for the next edit
- **Draft clearing on save** — a save clears a parked draft only when the draft body itself holds the saved text, so a newer draft survives even when the drafts file is empty, corrupt or behind the body
- **Truncated backup** — a backup whose header promises more notes than it holds is treated as corrupt, so restoring falls back to the previous backup and a saved copy never passes the truncated file off as verified
- **Oversized settings** — a settings file too large or unreadable to load counts as corrupt instead of missing, so it recovers from the previous copy, never rotates over it, and is never silently reset to defaults
- **Update rollback guard** — the guard is written before the exe swap instead of after it, so a crash during the swap still rolls back, and an update that never swapped is never rolled back
- **Already-gone notes and folders** — acting on a note or folder that is already gone refreshes and says so, instead of a success message and a phantom change in the window
- **Note deleted outside Folio** — unsaved text in the open note is parked as a draft with a Restore banner and a warning, instead of being stranded when the selection moves on
- **Restoring a vanished note** — Restore on a note deleted outside Folio now recreates it with the parked text instead of stranding it, a failed park can be retried, and a failed restore keeps its banner
- **Graphics recovery retries** — a spent recovery budget no longer rewrites drafts and backups every heartbeat while waiting
- **Local verbatim paths** — a `\\?\C:\` launch path opens normally, while network and device paths stay refused
- **Table borders** — shared cell edges draw one line again instead of double-thick inside and thin outside
- **File publishing failure** — a failed atomic swap can no longer delete the only settings or backup file, and linked targets keep their old behaviour
- **Linked folders** — a folder junction inside Notes is no longer scanned or written through
- **Crafted notes** — a note full of bare ampersands no longer makes link parsing crawl
- **Update rollback guard** — version spelling differences no longer clear the guard early, and a crafted attempt count cannot crash the launch
- **Settings and backup generations** — an empty settings file never rotates over the rescue copy, reopening unchanged keeps both backup generations, and a corrupt backup never rotates over the good previous one
- **Restore message** — restoring when nothing can be restored now says the backup failed its integrity check instead of claiming the notes are already present

## [2.3.2] - 2026-12-26

## What's different since 2.3.1

### Changed
- **Shadows** — menus, dialogs, panels and pills now cast a close, soft shadow attached to the surface instead of a detached glow pooling far below it

### Fixed
- **Note card borders** — resting cards keep a visible border in every palette and mode, clearer under the pointer and accent when chosen, instead of dissolving into the sidebar until selected
- **Panel and menu borders** — the shared glass border is stronger, so panels, menus, dialogs and ghost buttons keep their edge in light and dark themes
- **Menu and dialog clicks while opening** — hover and click targets follow the opening animation, so a click mid-animation lands on the control under the pointer instead of beside it
- **Menu separators and submenus** — clicking a separator no longer closes the menu, and a submenu never anchors to a row that has scrolled out of view
- **Toast and tooltip fit** — a long toast with Undo stays inside a small window at high zoom, and tooltip text stays inside its pill

## [2.3.1] - 2026-12-26

## What's different since 2.3.0

### Added
- **Create from the list** — right-click the blank space beneath your notes (or in an empty list) for a small menu: New note in the current folder, or New folder

### Fixed
- **Reopening maximized** — closing Folio maximized and reopening it no longer draws the window cropped into the top-left corner with black everywhere else; the resize that reopening sends is no longer dropped, and the drawing surface now follows the window size every frame so no missed resize can leave it stale
- **Remembered window place** — a window whose monitor was unplugged now reopens on the primary screen instead of the last one, a torn or repeated-line placement file is refused whole instead of guessed at, and the remembered size is scaled for the screen the window opens on rather than the screen the pointer is on
- **Update check reliability** — a failed check now names the exact stage and Windows error code instead of guessing offline, transient connection failures retry once, TLS 1.2/1.3 and the system proxy are requested explicitly, and a GitHub rate limit says so plainly


## [2.3.0] - 2026-12-25

## What's different since 2.2.0

### Added
- **Updates** — Folio checks GitHub for a newer release on start (turn it off in Preferences, Backup), shows the release notes in About, and installs only on your click: the download is verified against GitHub's SHA-256 digest, the previous exe is kept for rollback, and your notes folder is never touched

### Fixed
- **Update install safety** — closing Folio mid-install is refused instead of tearing the exe, Cancel works while verifying, and a failed install cleans up its staged download
- **Update rollback** — failed-start counting only runs for the real running copy, and your own files are never deleted by update cleanup
- **Update checks** — beta and prerelease builds are never offered as updates, a release without a Folio.exe asset shows View release instead of a dead Install button, and settings changed during a download are saved before the restart

## [2.2.0] - 2026-12-24

## What's different since 2.1.0

### Added
- **Presets** — twelve one-tap looks at the top of Preferences, Appearance (Focus, Emerald, Reading, Present, Code, Terminal, Compact, Large print, Sunset, Ocean, Paper and Defaults), plus a new Emerald palette: true-black with a green glow; one tap sets palette, mode, zoom, glass and editor together, the live preset is marked, and tweaking anything after reads as Custom

### Changed
- **Preferences** — remade: icon navigation with a clear chosen pill, settings grouped in cards, Dark/Light as one segmented control, backup actions in a two-column grid, and a top navigation row on narrow windows
- **Scrollbars** — one shared design everywhere: a quiet track lane with a wider, accent-tinted thumb that brightens and widens under the pointer, in the list, editor, preview, split view, menus and dialogs

### Fixed
- **Window buttons always work** — Close, Minimize and Maximize now respond with a dialog or menu open, and the close button owns the window's top-right corner instead of the resize edge

## [2.1.0] - 2026-12-21

## What's different since 2.0.4

### Added
- **Archive** — archive a note to put it out of the list without deleting it; archived notes stay plain files in `Notes/Archive/`
- **Import folder** — import a folder of `.md` and `.txt` files as notes, with duplicates skipped and existing notes never overwritten
- **HTML export** — export one note or the whole collection as standalone HTML files
- **Daily note** — one command opens today's note, named by its date, or creates it
- **Command palette** — Ctrl+O also runs commands by name, not only notes
- **Picture paste and drop** — paste a screenshot or drop a picture file onto the window and it is kept in `Notes/assets/` and linked in the note; drop a `.md` or `.txt` file to import it
- **Search filters** — `tag:`, `folder:`, `after:` and `before:` narrow a search, and the matching words are highlighted in the note list
- **Settings export, import and reset** — move settings between copies or back to the defaults, with the previous settings kept
- **Window memory** — size, position and maximized state are restored on the next start (`folio-window.txt`)
- **Two copies can run** — portable copies in different folders run side by side, each with its own notes
- Keyboard access to Preferences, sort, folders and scopes, tooltips on icon buttons, and an Empty Trash button that can be reached
- Page Up and Page Down move ten lines in the search, find and dialog fields, with Shift selecting

### Changed
- **Persian and Arabic search** — spelling variants now match each other, including text typed without the zero-width joiner
- Notes up to 32 MB open, edit, export and back up whole; larger files stay read-only and untouched
- Search, replace-all, cards and the preview do far less repeated work, so large libraries and large notes stay responsive
- The exe no longer needs the Visual C++ runtime installed; it runs on a clean Windows as one portable file
- A graphics driver reset no longer leaves a dead window: Folio rebuilds its window and keeps your text
- Long file paths work when Windows long paths are enabled, through the app manifest
- Sort order and the open scope are remembered between starts
- The formatting toolbar's lit buttons cost a fraction of a caret move in a long note
- Opening many notes in a row drops the least recently used one first, so the note you just left keeps its place
- **About** — remade: live library counts and size, the Notes folder with an Open button, and shortcuts and Preferences one click away, with no duplicate support button

### Fixed
- **Top borders are back in light mode** — the inner light line now sits inside the border instead of painting over it, so buttons, cards and panels show all four sides
- A note whose file name can't be used on Windows now says so plainly and offers Repair instead of opening unsaveable
- A crash between writing a recovery draft and recording it no longer loses the draft
- Damaged pins, folders, trash or drafts files are preserved and reported instead of being silently wiped
- Backup and export no longer drop large, duplicate-named or unreadable notes without saying so
- Deeply nested or unclosed HTML in a note can no longer crash or hang the preview
- Formatting no longer deletes text on single-tilde strikethrough or nests inside links
- Starting Folio from a folder it cannot write to now explains the problem instead of doing nothing
- Opening Folio a second time can no longer hang when the first copy is busy
- Rewriting the backup or the settings can no longer leave a moment with neither the new file nor the old one
- Saving a note no longer deletes a newer recovery draft parked by another window
- **Closing Folio now ends the process** — everything typed is flushed first, then Folio exits outright instead of depending on background threads and graphics teardown finishing, so no windowless copy can stay behind using CPU
- Text parked for a note is no longer deleted before its record is written
- A note changed outside Folio while you had unsaved text in it now says so at once instead of at the next failed save
- Pasting a picture that cannot be kept still pastes the text on the clipboard
- A note that could not be moved back out of Trash is now recorded in the log instead of disappearing
- The window's remembered place is now written atomically, so a power cut cannot tear it
- Clicking a tag with punctuation now filters by it instead of matching nothing
- A launch argument is checked before it touches the disk
- The app manifest is now covered by a test, so a dropped long-path or DPI setting cannot ship silently

## [2.0.4] - 2026-12-13

### Added
- The formatting toolbar shows which formatting is active at the caret
- Ctrl+1, Ctrl+2 and Ctrl+3 for headings, and Ctrl+Shift+X for strikethrough
- Line numbers sit cleanly on the editor surface, sized to the largest number, with the current line highlighted

### Changed
- The default colour theme is now Tangerine. Existing choices stay as they are, and the theme can be changed in Preferences at any time
- Every formatting button toggles: pressing it again removes the formatting instead of adding more
- Clicking a control no longer leaves an outline around it. The outline shows only when moving with the keyboard, and it fits the control itself instead of the whole row
- Switching notes no longer flashes. The new note appears complete right away
- Closing a dialog returns focus to where you were
- Undo and redo restore the whole selection, not just the caret

### Fixed
- Heading markers no longer stack up when the heading button is pressed again
- A note with very deeply nested quotes could crash the app
- An unclosed script tag could hide the rest of the note in the preview
- A damaged drafts file could delete parked drafts
- Restoring a backup could bring back notes that were deleted on purpose, and a note with a | in its name was lost on restore
- Undo put the caret in the wrong place in Persian and emoji text
- The folder button in Trash could move a different note
- When a note changes outside Folio, the menu now has Reload from Disk, Overwrite File, and Save a Copy
- Export could miss the last seconds of typing
- HTML tables and footnotes show correctly in the preview
- Spell underlines from the previous note could show on the next note
- The horizontal rule button could delete the selected text
- Ctrl+Shift+B, Ctrl+Shift+I and Ctrl+Shift+K also triggered the plain shortcuts
- Many small fixes: spell suggestions for the clicked word, triple-click selects a line, Shift+click extends the selection, and more

## [2.0.3] - 2026-12-12

A deep bug-fix release: the preview shows your lines as you typed them, and a long list of quiet bugs is gone.

### Changed
- Lines in the preview stay lines: pressing Enter ends the line, and a blank line starts a new paragraph
- Preview text uses the full text colour instead of a faded one

### Fixed
- Blockquotes, code blocks, and loose list items were missing from the preview
- The quick switcher could open a different note than the one shown, and search in Trash could open the wrong note
- Backups, trash, restore, and drafts had counting and collision bugs that could lose track of notes
- Typing the same letter over itself marked the note changed and saved it again
- The current find match now stands out, and its counter is exact
- Composition text (Persian, Chinese, Japanese) now shows in the find and replace fields while typing
- Messages no longer claim success when an action failed
- Opening Folio a second time no longer un-maximizes the window
- Cut keeps the text when the clipboard refuses it
- Many smaller fixes across the editor, search, folders, and dialogs

## [2.0.2] - 2026-12-12

A deep bug-fix and efficiency release: crashes hunted down, typing made exact, and the app now does no work when nothing is happening.

### Added
- Emoji from the emoji panel (Win+.) now type into the note

### Changed
- No more hard colour jumps: the open note, the Folders button, Preferences pages, colour themes and choice buttons ease into a soft accent tint instead of switching to a solid fill or a strong ring
- The open note's shadow is short and soft, note titles keep one weight when chosen so they never jump in width, and secondary text is a calm grey
- The left column sits on one grid: search and the button row share one height and corner, cards have even padding and rounder corners
- Backups run in the background instead of freezing the window, and after a failure they wait a minute before retrying, saying so once
- An idle window does no drawing work until something changes
- Find matches, word counts and tags are worked out once per change of the text instead of every frame, and a keystroke no longer copies the whole note
- Cut and paste are their own undo steps instead of merging with the typing around them
- Pictures in a note are only opened from inside the notes folder, so a note can never point Windows at a network share

### Fixed
- A crash anywhere in the window no longer closes Folio and loses unsaved text; it is logged and Folio keeps running
- Notes with an HTML entity at the end of a link, or non-English text right after an HTML tag, crashed the preview
- Replace and Replace All lost text when matches touched each other: replacing `ab` in `abab` now gives two replacements, not one
- Text finished with an input method (Persian, Chinese, Japanese) went into the note even while you were typing in search, find, or a dialog; it now goes where you are typing, and a half-typed word is finished in place before a click moves the caret
- An input method's half-typed text could stay on screen after it was finished or cancelled
- Right-clicking a word marked as misspelled right after an edit could crash, and spelling marks went stale after an edit that kept the note's length the same
- The view now follows the caret when typing, pasting, undoing, and with Ctrl+End, Ctrl+Home and every other key that moves it
- Notes saved with Windows line endings (Notepad's default) showed every line double-spaced
- Clicking the right half of an emoji or an accented letter put the caret inside it
- Ctrl+Right, Ctrl+Delete and double-click stopped in the middle of a letter with marks or a zero-width joiner (common in Persian)
- Alt+Down left the caret at the wrong column, and moving lines broke Windows line endings
- Shift+Tab with nothing selected did nothing at the start of a line
- A click right after the note changed could crash
- A malformed `%` escape in a picture path could crash the preview
- A backup file with a broken line count could crash restore
- File names like `CON .md` slipped past the reserved-name check
- The cards after the first eight stayed faded after the list animation
- The tilt wheel scrolled up and down

## [2.0.1] - 2026-12-12

An alignment and bug-fix release. Everything that was off by a little — caret, text, icons, cards, dialogs — now sits where it should, at every zoom.

### Added
- The find and replace fields, the folder name field, and the quick switcher now show a caret, so you can see where you are typing
- Text you are still composing with an input method (for example Persian or CJK) now shows in the editor while you type it, with the candidate window next to the caret

### Changed
- The caret in an empty note sits clear before the placeholder text instead of on top of it, and the placeholder uses the editor font, so the first typed letter lands exactly where the placeholder was
- Labels everywhere are centred on the letters themselves, not the line box, so text lines up with the icons next to it in buttons, cards, menus, and dialogs
- Corners, shadows, and borders now grow with the zoom setting instead of staying at their 100% size
- The status bar hides its items in a strict order when the window is narrow, so items no longer vanish and come back while resizing
- The source code is now Rust only, with no scripts

### Fixed
- Clicking in the editor or preview did nothing over the text itself — placing the caret, selecting, double-click, and right-click work again, and preview checkboxes respond
- Clicking the right half of a letter put the caret before it instead of after it; clicking above the first line jumped to the end of the note
- Ctrl+End and Ctrl+Home in a long note did not scroll to the caret
- Dragging the editor scrollbar in a long note disagreed with where the thumb was painted
- The preview clipped one-line code blocks, stretched tall pictures, ignored table column alignment, and put the heading rule in the wrong place
- Switching the editor font family kept drawing the old font until restart
- Keyboard focus in a scrolled dialog could land on a control that stayed hidden instead of scrolling into view
- Page Up and Page Down moved too far when the zoom was not 100%
- Slider values could land off their steps, and the filled part of the track showed a sliver past the thumb

## [2.0.0] - 2026-12-12

Folio is rewritten in Rust from the ground up: one portable file, the same notes, the same folders, the same look. A Folio folder from 1.1.0 opens exactly as it is, and still opens in 1.1.0 afterwards. Every file next to the program keeps its name and format, the sixteen palettes and liquid glass look are unchanged, and it is still fully offline.

### Added
- Gentle motion: dialogs, menus, cards and panes fade and slide in, hover states ease instead of snapping, and all motion follows Windows' "Show animations" setting and costs nothing when idle
- Line numbers that keep word wrap on
- Notes saved in older text formats are read with the right characters in Western, Turkish, Hebrew and Russian pages as well as Persian and Arabic ones
- The keyboard help lists every binding

### Changed
- One portable native program, written entirely in Rust — 2.8 MB, no web view inside
- Preferences is four short pages instead of one long scroll, with real switches and sliders
- Buttons act on release, as Windows' own do, and sliding off before letting go cancels
- The window opens centred and sized to the screen, fills the work area exactly when maximized, and takes the keyboard when it opens
- Confirming buttons all read CONFIRM
- "Download .md file" writes into Downloads itself and says where
- Copy with nothing selected no longer copies the whole note
- The pin and No-folder icons take their colour from the palette, so they stay visible on pale cards
- Settings live only in `settings.json` and its previous copy; there is no second hidden copy
- Animated pictures in the preview show their first frame
- Plain words everywhere: errors say what happened and what to do, and counts read "1 word" and "4 notes"

### Fixed
- Large libraries no longer stall typing when opening and searching; only the note cards on screen are drawn, and typing stays smooth in large notes
- The preview keeps working on very large notes instead of pausing, and pictures in it are scaled with a high-quality filter
- Sliders in Preferences drag properly

## [1.1.0] - 2026-11-28

### Added

- Previous versions: every note keeps earlier versions of itself —
  open a note's Previous Versions to read or restore one
- Crash recovery: work in progress is parked on disk as you type and
  offered back after a crash, a power cut, or a forced close
- Quick switcher: press Ctrl+O and type part of a title or folder
  name to jump straight to a note
- Find & Replace in the find bar (Ctrl+F) — and find now matches
  like search does, so "cafe" finds "café"
- Live updates: notes changed on disk by another program show up
  right away, and launching Folio with a note file opens that note
- Notes saved in other encodings (UTF-16, legacy Persian/Arabic
  code pages) open correctly and convert to UTF-8 when saved
- If something goes wrong, a `folio.log` next to the exe records
  what happened, so problems can actually be diagnosed

### Changed

- Search rebuilt: titles rank above body matches, "quoted phrases"
  and -word exclusions work, a small typo still finds the note, and
  it stays fast on large libraries
- Saving now warns instead of overwriting when the file changed on
  disk after you opened it
- The window appears only once notes, theme, and zoom are ready —
  no pop-in, color snap, or size jump at launch
- Editor and preview panes are solid instead of frosted, so
  resizing and scrolling stay smooth (menus and dialogs keep the
  glass)
- Every menu works fully from the keyboard

### Fixed

- The backup could stop updating after notes were deleted, and a
  damaged backup could bring deleted notes back; the backup now
  tracks deletions and checks its own integrity before a restore
- Settings could reset to defaults if a save was cut off mid-write;
  the previous settings copy is now restored instead
- Renaming a folder no longer unpins the notes inside it or strands
  their recovery drafts
- Code colors in the preview now meet the readability target on the
  real code-block background in every palette and mode
- A note that fails to load is now truly read-only — no edit path
  can change its text on screen
- Deleting, restoring, or deleting forever from the right-click
  menu now always acts on the exact copy you clicked, even when
  another folder holds a note with the same name — and the
  confirmation dialog quotes that copy's text
- A right-click menu opened with the mouse no longer pulls keyboard
  focus out of the editor when it closes
- Red, green, and amber status text inside dialogs now meets the
  readability target in every palette and mode — it could sink
  below it on a dialog's glass surface
- Keyword and function-name colors in code blocks are now clearly
  different from each other in every palette — in a few palettes
  they rendered as nearly the same color
- The ring around a selected control inside a dialog now meets the
  visibility target against the dialog surface too
- Arrow-key navigation in search follows the query you just typed
  instead of the previous one during the brief filter delay
- Escape closes the top dialog even when focus has fallen outside
  it (after clicking a non-focusable part of the dialog)
- The glassiness scale labels in Preferences now sit at the
  positions their values occupy on the track
- Unselected option cards in Preferences use the plain raised
  surface, matching the settings rows

## [1.0.17] - 2026-11-17

- Backup export now resolves Documents through the Windows
  known-folders API, so cloud folder redirection is respected;
  the app-folder fallback only triggers if Documents cannot be used
- About dialog now says Folio color themes (it showed another
  app's name)
- Release checksums are SHA-256 from this release on

## [1.0.16] - 2026-11-17

- Exported backup copies now go to a `Folio` folder in your Documents,
  outside the app folder (falls back to `Exports/` if Documents is
  unavailable)
- First frontend tests: the note-preview HTML sanitizer is covered by
  an automated test suite
- Updated the `rand` dependency to 0.10

## [1.0.15] - 2026-11-16

- Backup now keeps one previous generation (`All Notes.previous.txt`);
  if `All Notes.txt` is missing, restore falls back to it
- README and SECURITY now state plainly that notes are not encrypted
  and that the backup sits in the same folder — copy it elsewhere
- The 4 MB per-note limit is documented

## [1.0.14] - 2026-11-16

First public release.

### Included

- Portable single exe — notes, settings, pins, trash, and the backup file
  all live next to it; nothing is installed and nothing leaves the machine
- Notes as plain Markdown files; the first line is the note, files are
  named from the date, a slug of the first words (Persian, Arabic,
  Cyrillic, CJK, and Latin), and a random suffix
- Instant autosave (500 ms debounce, flushed on blur, note switch, and
  window close) with undo/redo that survives saves
- Folders as real subdirectories, drag-and-drop move, pin, duplicate,
  export, trash with restore
- Live search, sort by Created / Newest / Oldest / A–Z
- One-file backup (`All Notes.txt`) rewritten after every change, with
  restore of missing notes that never overwrites existing ones
- Liquid-glass UI, Dark and Light modes, 16 color palettes, zoom 90–150%
- Single-instance: launching Folio again focuses the running window
  instead of opening a second copy that could overwrite your notes
- Preview task checkboxes flip the exact source line they render,
  including ordered-list and blockquote tasks

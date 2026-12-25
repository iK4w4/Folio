# Security Policy

## Reporting a vulnerability

Report security issues privately — do not open a public issue.

- Telegram: [@AskKawaBot](https://t.me/AskKawaBot)

You will get a reply as soon as possible. A fix ships in the next release
when the report is confirmed.

## Scope notes

Folio has no accounts and stores notes as plain Markdown files next to
the exe. Its only network use is the update check: a GET of the public
latest-release data from api.github.com, plus the Folio.exe asset from
GitHub's release hosts when the user clicks Install. The download must
match GitHub's SHA-256 digest or it is refused; the previous exe is kept
beside the new one until the new copy has started successfully, and a
failed start rolls back. The check can be turned off in Preferences. The most
sensitive thing Folio handles is the content of your own notes on your
own machine.

Notes are **not encrypted** and there is no app lock: anyone who can
open the Folio folder can read every note. That is the deliberate
tradeoff of plain files you own — protect the folder itself if the
notes are private.

Reports that matter most:

- Any way for note content to be lost, corrupted, or overwritten silently
- Any way for a crafted note file or folder name to make the app read or
  write outside its own folder
- Any way for a crafted note to make the preview load remote content
  or act outside the app

## Verifying a download

Release executables are published on the
[Releases](https://github.com/iK4w4/Folio/releases) page; GitHub lists
the SHA-256 digest beside each asset. Compare it with the file you
downloaded before running it.

# Ferrum 0.2.13

Ferrum is a keyboard-centric dual-pane file manager for Windows, built with Tauri 2, Rust and Svelte 5. Licensed MIT OR Apache-2.0.

> **Pre-release, unsigned.** The installer is not code-signed, so Windows SmartScreen will show a warning. See "Unsigned installer" below before you install.

0.2.13 builds on [0.2.12](../v0.2.12/RELEASE-NOTES.md). Everything in 0.2.12 and earlier is still there; this page lists what is new.

## What is new

- **Hover preview (optional).** Rest the pointer on an image or a video in the list or grid to see a larger picture, or one still frame of the video. Off by default; turn it on in Settings.
- **Recycle Bin page.** Open it from the sidebar or the command palette. It lists what you deleted on local fixed and removable drives. You can filter and sort, restore, restore to another folder (with Skip / Overwrite / Rename when a name exists), delete permanently and empty the bin. Permanent delete and Empty ask first.
- **Open in VS Code** and **Open Terminal Here as Administrator**, from the command palette and the row menu. The administrator terminal is Command Prompt or PowerShell, never Windows Terminal; Ferrum asks first, then Windows shows its own UAC prompt.
- **Portable devices (experimental).** Phones and cameras connected over MTP appear under Devices in Places. You can browse them, copy files and folders both ways and open files. Nothing on a device is ever deleted or overwritten. **This has never been tested with a real phone.**
- **Faster ZIP packing of many small files:** 5,000 files (164 MB) took 0.97 s instead of 4.73 s on the test machine ([benchmarks](../../benchmarks.md)). One large file is not faster.
- **Fixed:** a single file over 4 GiB could not be packed into a ZIP.
- **Interface language: English or Bahasa Indonesia**, in Settings > Appearance > Language. English is the default. Several settings texts that were Indonesian for everyone are now English unless you choose Indonesian. Some screens are not translated yet (see KNOWN-ISSUES.md).
- **Signed in-app update: in the code, but off.** No signing key is built into this release, so the feature is hidden and makes no network request. You still upgrade by running the new setup.

Details: [CHANGELOG.md](CHANGELOG.md).

## Not active in this release

Code for scheduled and folder-watching automations is part of the build, but it is **not exposed**: the Automation screen is off in release builds (the sidebar entry is greyed out) and there is no way to create an automation, so nothing runs by itself. Sync profiles are manual: they run only when you press Run now.

## System requirements

- Windows 10 or 11, 64-bit (x64). Linux, macOS and ARM64 are not supported.
- Microsoft Edge WebView2 Runtime. If it is missing the setup downloads it, so that machine needs internet access during install.
- Administrator rights to install (the setup installs per machine to `C:\Program Files\Ferrum`).
- Optional: WinRAR 7.00 or newer, only if you want to create RAR archives.

## Install

1. Download `Ferrum_0.2.13_x64-setup.exe` from the assets below.
2. Check its SHA-256 (see "Unsigned installer").
3. Run it and accept the administrator prompt.
4. On a fresh configuration the setup asks how to run the optional indexer service (High performance or Shared). Silent installs (`/S`) choose Shared; pass `/INDEXERMODE=high_performance` or `/INDEXERMODE=shared` to choose.

### Unsigned installer

The installer and `ferrum.exe` are not code-signed. SmartScreen shows "Windows protected your PC" on first run.

1. Compare the SHA-256 of your download with the digest GitHub shows next to the asset:
   `Get-FileHash .\Ferrum_0.2.13_x64-setup.exe -Algorithm SHA256`
2. If they match, click **More info**, then **Run anyway**.
3. If they do not match, delete the file and download again. Do not run it.

## Upgrade

Run the new setup over the 0.2.12 (or older) install. Settings, session, Hotlist and Activity history are kept. Downgrading is not supported. Details: [UPGRADE-NOTES.md](UPGRADE-NOTES.md).

## Uninstall

Windows Settings > Apps > Ferrum > Uninstall. Tick **Delete the application data** only if you also want your settings and history removed; an upgrade never deletes data. Your own folders are never touched.

## Known issues (main ones)

- Not code-signed. Pre-release.
- **Portable devices are experimental:** never tested with a real phone. There is no delete, rename, move or overwrite on a device, and nothing can be dragged out of a device pane.
- The Recycle Bin page shows only your own deleted items on local fixed and removable drives, not on network drives. **Empty** empties the Recycle Bin of all drives.
- Indonesian and English are not complete: AI, Automation, Sync, Activity, Disk Usage, the viewers, several tool dialogs, native prompts and backend error details are not translated, and some of them show Indonesian in English mode.
- There is no in-app update in this release: the feature is switched off because no signing key is built in.
- With "Use Ferrum as the default file manager" on, Win+E still opens Explorer, and a user who was not signed in while Ferrum was uninstalled keeps the folder handler (recovery steps in KNOWN-ISSUES.md).
- The image viewer reads files from disk only: F3 on an image inside an archive opens Quick View. An SVG larger than 2 MiB keeps its icon in Thumbnail View. The thumbnail size goes back to Medium after a restart unless you save it in a view preset.
- Dragging out of Ferrum takes items from one folder at a time (up to 10,000) and is always a copy; a whole drive or share root cannot be dragged out.
- Recent items are not checked for existence, so a deleted or moved file can still appear; watched folders are scanned at the top level only.
- **Not manually verified before this release:** hover preview; the Recycle Bin page (including a real Empty and a restore across drives); the administrator terminal prompt; VS Code launch; the language switch in the packaged window; ZIP packing on a hard disk or network drive; everything about portable devices; and the items still open from earlier releases (see KNOWN-ISSUES.md).
- Ferrum ships a patched copy of the `sevenz-rust2` library until upstream releases the fix; a valid 7z with more than about one million header entries is refused.
- Still open: a share that reaches this computer through its LAN IP or a hosts-file alias is not recognised as local; files with reserved device names cannot go to the Recycle Bin; RAR limits, 7z solid blocks over 256 MiB for preview, PDF preview limits, a moved file loses its comment.

Full list: [KNOWN-ISSUES.md](KNOWN-ISSUES.md).

## More

- [CHANGELOG.md](CHANGELOG.md): what changed since 0.2.12.
- [UPGRADE-NOTES.md](UPGRADE-NOTES.md): upgrade from 0.2.12 and what happens to your data.
- 0.2.0 documents that still apply: [FEATURES.md](../v0.2.0/FEATURES.md), [SHORTCUTS.md](../v0.2.0/SHORTCUTS.md).
- Security reports: see [SECURITY.md](../../../SECURITY.md) (GitHub private advisories).
- Third-party licences: Settings > "Third-party notices", or `THIRD-PARTY-NOTICES.txt` in the install folder.

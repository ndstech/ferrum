# Ferrum 0.2.14

Ferrum is a keyboard-centric dual-pane file manager for Windows, built with Tauri 2, Rust and Svelte 5. Licensed MIT OR Apache-2.0.

> **Pre-release, unsigned.** The installer is not code-signed, so Windows SmartScreen will show a warning. See "Unsigned installer" below before you install.

0.2.14 builds on [0.2.13](../v0.2.13/RELEASE-NOTES.md). Everything in 0.2.13 and earlier is still there; this page lists what is new. It is a fix release: **if you open password-protected ZIP archives from others, upgrade.**

## What is new

- **Fixed: closing could hang.** When WebView2 did not answer, Ferrum stayed running for ever. The process now ends after about 5 to 8 seconds.
- **Fixed: upgrades could keep the old search-index service.** The setup now waits for `ferrum-indexer.exe` and replaces it, and the service is running after the upgrade.
- **Security: ZIP library upgraded to 9.10.1.** A tampered entry in a password-protected ZIP is now detected and refused. Ferrum up to 0.2.13 was affected ([GHSA-8hxf-qr8p-62x4](https://github.com/advisories/GHSA-8hxf-qr8p-62x4)): an archive changed without the password could pass Test and be extracted. The two other advisories fixed by the same upgrade (GHSA-m665-v7pm-7grj, GHSA-q7v9-x93c-xqv3) were not exploitable in Ferrum.
- **Extraction size limit** now also covers password-protected ZIPs.
- **Office text preview:** the entry-count limit check now reads ZIP64 files the same way the ZIP library does.

Details: [CHANGELOG.md](CHANGELOG.md).

## Not active in this release

Code for scheduled and folder-watching automations is part of the build, but it is **not exposed**: the Automation screen is off in release builds (the sidebar entry is greyed out) and there is no way to create an automation, so nothing runs by itself. Sync profiles are manual: they run only when you press Run now.

## System requirements

- Windows 10 or 11, 64-bit (x64). Linux, macOS and ARM64 are not supported.
- Microsoft Edge WebView2 Runtime. If it is missing the setup downloads it, so that machine needs internet access during install.
- Administrator rights to install (the setup installs per machine to `C:\Program Files\Ferrum`).
- Optional: WinRAR 7.00 or newer, only if you want to create RAR archives.

## Install

1. Download `Ferrum_0.2.14_x64-setup.exe` from the assets below.
2. Check its SHA-256 (see "Unsigned installer").
3. Run it and accept the administrator prompt.
4. On a fresh configuration the setup asks how to run the optional indexer service (High performance or Shared). Silent installs (`/S`) choose Shared; pass `/INDEXERMODE=high_performance` or `/INDEXERMODE=shared` to choose.

### Unsigned installer

The installer and `ferrum.exe` are not code-signed. SmartScreen shows "Windows protected your PC" on first run.

1. Compare the SHA-256 of your download with the digest GitHub shows next to the asset:
   `Get-FileHash .\Ferrum_0.2.14_x64-setup.exe -Algorithm SHA256`
2. If they match, click **More info**, then **Run anyway**.
3. If they do not match, delete the file and download again. Do not run it.

## Upgrade

Run the new setup over the 0.2.13 (or older) install. Settings, session, Hotlist and Activity history are kept. Downgrading is not supported. Details: [UPGRADE-NOTES.md](UPGRADE-NOTES.md).

## Uninstall

Windows Settings > Apps > Ferrum > Uninstall. Tick **Delete the application data** only if you also want your settings and history removed; an upgrade never deletes data. Your own folders are never touched.

## Known issues (main ones)

- Not code-signed. Pre-release.
- Sending a close message to Ferrum's internal untitled window (for example `taskkill` without `/F`) leaves Ferrum unable to close. Use `taskkill /F` or Task Manager.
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

- [CHANGELOG.md](CHANGELOG.md): what changed since 0.2.13.
- [UPGRADE-NOTES.md](UPGRADE-NOTES.md): upgrade from 0.2.13 and what happens to your data.
- 0.2.0 documents that still apply: [FEATURES.md](../v0.2.0/FEATURES.md), [SHORTCUTS.md](../v0.2.0/SHORTCUTS.md).
- Security reports: see [SECURITY.md](../../../SECURITY.md) (GitHub private advisories).
- Third-party licences: Settings > "Third-party notices", or `THIRD-PARTY-NOTICES.txt` in the install folder.

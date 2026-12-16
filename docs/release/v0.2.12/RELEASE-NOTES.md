# Ferrum 0.2.12

Ferrum is a keyboard-centric dual-pane file manager for Windows, built with Tauri 2, Rust and Svelte 5. Licensed MIT OR Apache-2.0.

> **Pre-release, unsigned.** The installer is not code-signed, so Windows SmartScreen will show a warning. See "Unsigned installer" below before you install.

0.2.12 builds on [0.2.11](../v0.2.11/RELEASE-NOTES.md). Everything in 0.2.11 and earlier is still there; this page lists what is new.

## What is new

- **The Background Transfer Manager opens by itself** when a copy or move starts (F5/F6, drag and drop, paste, context menu), so you can see the job is running. It opens passively: no dark overlay, no focus grab, and your keyboard shortcuts keep working. Opening it yourself (Alt+B or the toolbar) is unchanged. A new Settings switch, **Show queue when copying or moving**, turns this off (on by default). Sync, Automation and AI runs have their own screens and are not affected.
- **Use Ferrum as the default file manager (optional).** Settings > Appearance has a new switch, off by default. When on, folders opened from other apps, and "Show in folder" (for example from a Chrome download or Telegram), open in Ferrum with the file selected. Control Panel and other system folders, and Win+E, still open in Explorer. Turning the switch off, or uninstalling Ferrum, gives folders back to Explorer. The setting is per Windows user and changes only that user's registry (HKCU); nothing is elevated.

Details: [CHANGELOG.md](CHANGELOG.md).

## Not active in this release

Code for scheduled and folder-watching automations is part of the build, but it is **not exposed**: the Automation screen is off in release builds (the sidebar entry is greyed out) and there is no way to create an automation, so nothing runs by itself. Sync profiles are manual: they run only when you press Run now.

## System requirements

- Windows 10 or 11, 64-bit (x64). Linux, macOS and ARM64 are not supported.
- Microsoft Edge WebView2 Runtime. If it is missing the setup downloads it, so that machine needs internet access during install.
- Administrator rights to install (the setup installs per machine to `C:\Program Files\Ferrum`).
- Optional: WinRAR 7.00 or newer, only if you want to create RAR archives.

## Install

1. Download `Ferrum_0.2.12_x64-setup.exe` from the assets below.
2. Check its SHA-256 (see "Unsigned installer").
3. Run it and accept the administrator prompt.
4. On a fresh configuration the setup asks how to run the optional indexer service (High performance or Shared). Silent installs (`/S`) choose Shared; pass `/INDEXERMODE=high_performance` or `/INDEXERMODE=shared` to choose.

### Unsigned installer

The installer and `ferrum.exe` are not code-signed. SmartScreen shows "Windows protected your PC" on first run.

1. Compare the SHA-256 of your download with the digest GitHub shows next to the asset:
   `Get-FileHash .\Ferrum_0.2.12_x64-setup.exe -Algorithm SHA256`
2. If they match, click **More info**, then **Run anyway**.
3. If they do not match, delete the file and download again. Do not run it.

## Upgrade

Run the new setup over the 0.2.11 (or older) install. Settings, session, Hotlist and Activity history are kept. Downgrading is not supported. Details: [UPGRADE-NOTES.md](UPGRADE-NOTES.md).

## Uninstall

Windows Settings > Apps > Ferrum > Uninstall. Tick **Delete the application data** only if you also want your settings and history removed; an upgrade never deletes data. Your own folders are never touched.

## Known issues (main ones)

- Not code-signed. Pre-release.
- With "Use Ferrum as the default file manager" on, Win+E still opens Explorer, and a user who was not signed in while Ferrum was uninstalled keeps the folder handler (recovery steps in KNOWN-ISSUES.md).
- The image viewer reads files from disk only: F3 on an image inside an archive opens Quick View. An SVG larger than 2 MiB keeps its icon in Thumbnail View. The thumbnail size goes back to Medium after a restart unless you save it in a view preset.
- Dragging out of Ferrum takes items from one folder at a time (up to 10,000) and is always a copy; a whole drive or share root cannot be dragged out.
- Recent items are not checked for existence, so a deleted or moved file can still appear; watched folders are scanned at the top level only.
- **Not manually verified before this release:** the default-file-manager setting (Settings > Appearance) was tested by scripts and on a real Windows 11 machine from the command line, but not yet by a person in the UI; and, from 0.2.11, mouse Back/Forward buttons, window size/position restore, WSL and OneDrive entries in Places and `E` to Jepret in the packaged window; and, from earlier releases, the Recent view and the Ctrl+K group, the cursor landing on the new item after F7 or Shift+F4, 7z Ultra (text) on large real-world text sets, AI actions against a real provider, Explorer clipboard round trips, Menu key / Shift+F10 / Ctrl+Tab in the packaged window, and the close guard with a hung window.
- Ferrum ships a patched copy of the `sevenz-rust2` library until upstream releases the fix; a valid 7z with more than about one million header entries is refused.
- Still open: a share that reaches this computer through its LAN IP or a hosts-file alias is not recognised as local; files with reserved device names cannot go to the Recycle Bin; RAR limits, 7z solid blocks over 256 MiB for preview, PDF preview limits, a moved file loses its comment, no auto-updater.

Full list: [KNOWN-ISSUES.md](KNOWN-ISSUES.md).

## More

- [CHANGELOG.md](CHANGELOG.md): what changed since 0.2.11.
- [UPGRADE-NOTES.md](UPGRADE-NOTES.md): upgrade from 0.2.11 and what happens to your data.
- 0.2.0 documents that still apply: [FEATURES.md](../v0.2.0/FEATURES.md), [SHORTCUTS.md](../v0.2.0/SHORTCUTS.md).
- Security reports: see [SECURITY.md](../../../SECURITY.md) (GitHub private advisories).
- Third-party licences: Settings > "Third-party notices", or `THIRD-PARTY-NOTICES.txt` in the install folder.

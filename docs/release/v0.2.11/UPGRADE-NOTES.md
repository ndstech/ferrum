# Ferrum 0.2.11 — upgrade notes

For people moving from 0.2.10 to 0.2.11. Windows 10/11 x64 only. There is no auto-updater: you upgrade by running the new setup over the old install.
Coming from 0.2.9 or earlier? Read the [0.2.10 upgrade notes](../v0.2.10/UPGRADE-NOTES.md) and the ones before it first; everything in them still applies.

## Installing over 0.2.10

- Run `Ferrum_0.2.11_x64-setup.exe`. It installs **per machine** to `C:\Program Files\Ferrum`, asks for administrator rights once and replaces the 0.2.10 files. Nothing to uninstall first.
- **The installer is not signed.** Windows SmartScreen will warn. Check the SHA-256 shown on the release page (`Get-FileHash .\Ferrum_0.2.11_x64-setup.exe -Algorithm SHA256`), then choose More info > Run anyway.
- Finish or cancel running file operations and archive jobs first: the setup replaces `ferrum.exe`.
- The optional `FerrumIndexer` service is stopped before files are replaced and registered again afterwards. Its mode is kept.

## Your data

Settings, session, Directory Hotlist, Activity history, comments, sync profiles, view presets, AI provider setup and the `Rar.exe` path stay as they were; locations are in the [0.2.0 table](../v0.2.0/UPGRADE-NOTES.md#your-data). An upgrade never deletes data.

**No store or schema migration happens between 0.2.10 and 0.2.11.** The Activity database (schema v13) and the automation store (schema 2) are unchanged. `config.json` only gains optional fields, which older files simply do not have:

- `lastSort` (the last sort you chose),
- `showOnedrivePlace` and `showLinuxPlace` (both default to on),
- `imageEditorPath` (optional; the program the image viewer's `E` key starts, default Jepret).

A new file, `window-state.json`, is written in the same config folder as `config.json`. It holds the window size, position and maximized state. Delete it to get the first-run behaviour (maximized) again. If you downgrade to 0.2.10, these fields and the file are ignored.

## Behaviour that differs from 0.2.10

- **Enter or double-click on a local image opens the built-in viewer** instead of the default Windows app. Shift+Enter (or `O` in the viewer) opens it in the default app. Images in archives and in the Recent view still open with Windows.
- **`E` in the image viewer** starts Jepret if it is installed. The first time, Ferrum asks you to confirm the program path.
- **The window opens where you left it.** The first run after upgrading opens maximized, because there is no saved state yet.
- **Mouse Back/Forward buttons** navigate the pane history instead of doing nothing.
- **Places** shows OneDrive and Linux (WSL) groups when they exist. Turn them off in Settings.
- Grid arrow-key focus, column header divider and remembered sort: see the [changelog](CHANGELOG.md).

## Not available in 0.2.11

Same as 0.2.10: Automation, "Browse..." folder button in Sync profiles, RAR creation without your own WinRAR, archive update in place, encrypted archive creation, multi-volume archives, search inside archives, MSI, code signing, auto-update, Linux and macOS builds.

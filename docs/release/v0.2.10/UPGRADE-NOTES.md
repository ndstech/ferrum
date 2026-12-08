# Ferrum 0.2.10 — upgrade notes

For people moving from 0.2.9 to 0.2.10. Windows 10/11 x64 only. There is no auto-updater: you upgrade by running the new setup over the old install.
Coming from 0.2.8 or earlier? Read the [0.2.9 upgrade notes](../v0.2.9/UPGRADE-NOTES.md) and the ones before it first; everything in them still applies.

## Installing over 0.2.9

- Run `Ferrum_0.2.10_x64-setup.exe`. It installs **per machine** to `C:\Program Files\Ferrum`, asks for administrator rights once and replaces the 0.2.9 files. Nothing to uninstall first.
- **The installer is not signed.** Windows SmartScreen will warn. Check the SHA-256 shown on the release page (`Get-FileHash .\Ferrum_0.2.10_x64-setup.exe -Algorithm SHA256`), then choose More info > Run anyway.
- Finish or cancel running file operations and archive jobs first: the setup replaces `ferrum.exe`.
- The optional `FerrumIndexer` service is stopped before files are replaced and registered again afterwards. Its mode is kept.

## Your data

Settings, session, Directory Hotlist, Activity history, comments, sync profiles, view presets, AI provider setup and the `Rar.exe` path stay as they were; locations are in the [0.2.0 table](../v0.2.0/UPGRADE-NOTES.md#your-data). An upgrade never deletes data.

**No store or schema migration happens between 0.2.9 and 0.2.10.** No change to `config.json`, `hotlist.json`, the Activity database (schema v13) or the automation store (schema 2).

## Behaviour that differs from 0.2.9

- **Drag several files out.** Dragging a selection into another app (for example a Telegram chat) now carries every selected file, in Details, Grid and Thumbnail views.
- **Ctrl+4: copy paths for a file dialog.** Copies the selection as `"path1" "path2"` on one line, to paste into the "File name" box of a Windows Open dialog. Ctrl+3 is unchanged.
- **Arrow keys in Grid and Thumbnail views.** Left/Right move by one item, Up/Down by one row, PageUp/PageDown by a page of rows.
- **Ctrl+click in Thumbnail view** no longer makes the view jump upward.
- **Recent** also watches the `AI-Output` folder in your user profile, when it exists and you have not chosen your own watched folders.

## Not available in 0.2.10

Same as 0.2.9: Automation, "Browse..." folder button in Sync profiles, RAR creation without your own WinRAR, archive update in place, encrypted archive creation, multi-volume archives, search inside archives, MSI, code signing, auto-update, Linux and macOS builds.

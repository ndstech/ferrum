# Ferrum 0.2.12 — upgrade notes

For people moving from 0.2.11 to 0.2.12. Windows 10/11 x64 only. There is no auto-updater: you upgrade by running the new setup over the old install.
Coming from 0.2.10 or earlier? Read the [0.2.11 upgrade notes](../v0.2.11/UPGRADE-NOTES.md) and the ones before it first; everything in them still applies.

## Installing over 0.2.11

- Run `Ferrum_0.2.12_x64-setup.exe`. It installs **per machine** to `C:\Program Files\Ferrum`, asks for administrator rights once and replaces the 0.2.11 files. Nothing to uninstall first.
- **The installer is not signed.** Windows SmartScreen will warn. Check the SHA-256 shown on the release page (`Get-FileHash .\Ferrum_0.2.12_x64-setup.exe -Algorithm SHA256`), then choose More info > Run anyway.
- Finish or cancel running file operations and archive jobs first: the setup replaces `ferrum.exe`.
- The optional `FerrumIndexer` service is stopped before files are replaced and registered again afterwards. Its mode is kept.

## Your data

Settings, session, Directory Hotlist, Activity history, comments, sync profiles, view presets, AI provider setup and the `Rar.exe` path stay as they were; locations are in the [0.2.0 table](../v0.2.0/UPGRADE-NOTES.md#your-data). An upgrade never deletes data.

**No store or schema migration happens between 0.2.11 and 0.2.12.** The Activity database (schema v13) and the automation store (schema 2) are unchanged. `config.json` only gains one optional field, which older files simply do not have:

- `openQueueOnTransfer` (default on): whether the Background Transfer Manager opens by itself when a copy or move starts.

If you downgrade to 0.2.11, this field is ignored.

**The default-file-manager setting is not in `config.json`.** It is per Windows user and is stored in that user's registry (`HKCU\Software\Classes\Directory\shell`, `Drive\shell` and `HKCU\Software\Ferrum\ShellIntegration`). It is **off** after the upgrade, so folders keep opening in Explorer until you turn on Settings > Appearance > Use Ferrum as the default file manager. Turning it off restores the previous defaults. The uninstaller restores them for every signed-in account; an account that was not signed in keeps the entry (see KNOWN-ISSUES.md).

## Behaviour that differs from 0.2.11

- **The Background Transfer Manager opens by itself** when a copy or move starts, without taking keyboard focus. Turn this off in Settings with **Show queue when copying or moving**.
- **Default file manager:** nothing changes until you opt in. When on, folders opened from other apps and "Show in folder" open in Ferrum; Control Panel, system folders and Win+E stay in Explorer.

## Not available in 0.2.12

Same as 0.2.11: Automation, "Browse..." folder button in Sync profiles, RAR creation without your own WinRAR, archive update in place, encrypted archive creation, multi-volume archives, search inside archives, MSI, code signing, auto-update, Linux and macOS builds.

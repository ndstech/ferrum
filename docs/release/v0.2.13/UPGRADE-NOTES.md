# Ferrum 0.2.13 — upgrade notes

For people moving from 0.2.12 to 0.2.13. Windows 10/11 x64 only. You upgrade by running the new setup over the old install. The in-app update is in the code but switched off in this release, because no signing key is built in.
Coming from 0.2.11 or earlier? Read the [0.2.12 upgrade notes](../v0.2.12/UPGRADE-NOTES.md) and the ones before it first; everything in them still applies.

## Installing over 0.2.12

- Run `Ferrum_0.2.13_x64-setup.exe`. It installs **per machine** to `C:\Program Files\Ferrum`, asks for administrator rights once and replaces the 0.2.12 files. Nothing to uninstall first.
- **The installer is not signed.** Windows SmartScreen will warn. Check the SHA-256 shown on the release page (`Get-FileHash .\Ferrum_0.2.13_x64-setup.exe -Algorithm SHA256`), then choose More info > Run anyway.
- Finish or cancel running file operations and archive jobs first: the setup replaces `ferrum.exe`.
- The optional `FerrumIndexer` service is stopped before files are replaced and registered again afterwards. Its mode is kept.

## Your data

Settings, session, Directory Hotlist, Activity history, comments, sync profiles, view presets, AI provider setup and the `Rar.exe` path stay as they were; locations are in the [0.2.0 table](../v0.2.0/UPGRADE-NOTES.md#your-data). An upgrade never deletes data.

**No store or schema migration happens between 0.2.12 and 0.2.13.** The Activity database (schema v13) and the automation store (schema 2) are unchanged. `config.json` only gains optional fields, which older files simply do not have:

- `hoverPreview` (default off): the hover preview of images and videos.
- `language` (`en` by default, or `id`): the interface language.
- `checkForUpdates` (default on): the daily update check. It does nothing in this release.

If you downgrade to 0.2.12, these fields are ignored.

## Behaviour that differs from 0.2.12

- **Language:** English is the default. Several settings texts that were Indonesian for everyone are now English. Choose Bahasa Indonesia in Settings > Appearance > Language.
- **Places** has a Recycle Bin entry, and phones and cameras appear under Devices when connected (experimental).
- **Hover preview:** nothing changes until you turn it on.

## Not available in 0.2.13

Automation, "Browse..." folder button in Sync profiles, RAR creation without your own WinRAR, archive update in place, encrypted archive creation, multi-volume archives, search inside archives, MSI, code signing, in-app update (switched off), Linux and macOS builds.

# Ferrum 0.2.14 — upgrade notes

For people moving from 0.2.13 to 0.2.14. Windows 10/11 x64 only. You upgrade by running the new setup over the old install. The in-app update is in the code but switched off in this release, because no signing key is built in.
Coming from 0.2.12 or earlier? Read the [0.2.13 upgrade notes](../v0.2.13/UPGRADE-NOTES.md) and the ones before it first; everything in them still applies.

## Installing over 0.2.13

- Run `Ferrum_0.2.14_x64-setup.exe`. It installs **per machine** to `C:\Program Files\Ferrum`, asks for administrator rights once and replaces the old files. Nothing to uninstall first.
- **The installer is not signed.** Windows SmartScreen will warn. Check the SHA-256 shown on the release page (`Get-FileHash .\Ferrum_0.2.14_x64-setup.exe -Algorithm SHA256`), then choose More info > Run anyway.
- Finish or cancel running file operations and archive jobs first, and close Ferrum: the setup replaces `ferrum.exe`. If an older Ferrum does not close, end it in Task Manager.
- The optional `FerrumIndexer` service is stopped before files are replaced and registered again afterwards. Its mode is kept. The old service can take a while to save its indexes: the setup waits up to 180 seconds for `ferrum-indexer.exe`, and then moves the old file aside.

## Your data

Settings, session, Directory Hotlist, Activity history, comments, sync profiles, view presets, AI provider setup and the `Rar.exe` path stay as they were; locations are in the [0.2.0 table](../v0.2.0/UPGRADE-NOTES.md#your-data). An upgrade never deletes data. There is no store or schema migration between 0.2.13 and 0.2.14.

## Behaviour that differs from 0.2.13

- **Password-protected ZIP:** an entry that fails its authentication check is refused. A preview that shows only the start of an encrypted entry checks the whole entry first, so it can take longer, and an entry over 512 MiB is refused there.
- **ZIP entry names** are read as UTF-8 when valid and as CP437 otherwise, whatever the archive's UTF-8 flag says. An entry that declares a smaller size than its real data is refused.
- **Closing:** if a close gets stuck, Ferrum ends its own process after about 5 to 8 seconds.

## Not available in 0.2.14

Automation, "Browse..." folder button in Sync profiles, RAR creation without your own WinRAR, archive update in place, encrypted archive creation, multi-volume archives, search inside archives, MSI, code signing, in-app update (switched off), Linux and macOS builds.

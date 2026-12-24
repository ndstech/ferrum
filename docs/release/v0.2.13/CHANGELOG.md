# Ferrum 0.2.13 — changelog

- **Hover preview (optional).** Rest the pointer on an image or a video in the list or grid to see a larger picture, or one still frame of the video. Off by default; turn it on in Settings.
- **Recycle Bin page.** Open it from the sidebar or the command palette. It lists what you deleted on local fixed and removable drives. You can filter and sort, restore, restore to another folder (with Skip / Overwrite / Rename when a name exists), delete permanently and empty the bin. Permanent delete and Empty ask first.
- **Open in VS Code** and **Open Terminal Here as Administrator**, from the command palette and the row menu. The administrator terminal is Command Prompt or PowerShell, never Windows Terminal; Ferrum asks first, then Windows shows its own UAC prompt.
- **Portable devices (experimental).** Phones and cameras connected over MTP appear under Devices in Places. You can browse them, copy files and folders both ways and open files. Nothing on a device is ever deleted or overwritten. **This has never been tested with a real phone.**
- **Faster ZIP packing of many small files:** 5,000 files (164 MB) took 0.97 s instead of 4.73 s on the test machine ([benchmarks](../../benchmarks.md)). One large file is not faster.
- **Fixed:** a single file over 4 GiB could not be packed into a ZIP.
- **Interface language: English or Bahasa Indonesia**, in Settings > Appearance > Language. English is the default. Several settings texts that were Indonesian for everyone are now English unless you choose Indonesian. Some screens are not translated yet (see KNOWN-ISSUES.md).
- **Signed in-app update: in the code, but off.** No signing key is built into this release, so the feature is hidden and makes no network request. You still upgrade by running the new setup.

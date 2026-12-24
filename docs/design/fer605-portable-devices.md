# FER-605: portable devices (MTP/WPD)

Status: design by the Supervisor session, 2026-12-24.

## Decision

Phones and cameras are shown as a separate location type, not as fake disk paths.

- Pane location: `mtp:\\<device>\<storage>\<folder>\...`. `<device>` is a short token the backend
  assigns to a connected device. The display name is separate.
- Only the new `portable_*` commands accept `mtp:` locations. Every existing filesystem command
  keeps going through `path_guard`, which must refuse them. A feature that was not written for
  devices therefore fails closed instead of touching the wrong path.
- Object names come from the device and are untrusted. Two objects can share a name, so the backend
  keeps the WPD object id per listed row and the frontend refers to rows by an opaque id.

## Backend

- Module `src-tauri/src/portable/`, with a `PortableBackend` trait: list devices, list a folder,
  read an object, create an object, create a folder. A WPD implementation and an in-memory mock.
- WPD COM objects live on one dedicated thread per device. Calls are queued to it, with a timeout
  on the caller side so a hung phone cannot freeze the UI.
- Listing is paged and can be cancelled. It reports entries it could not read and whether it was
  cut off. A busy device is asked again briefly.
- **Nothing is ever deleted on a device**: the backend trait has no delete. A cancelled or failed
  copy cancels the stream; if an object of that name is there afterwards, the user is told its name.
- Only `DEVICE_NOT_CONNECTED`, `NO_SUCH_DEVICE` and `DEVICE_REMOVED` mean disconnected by
  themselves; other failures are checked against the device list. "Cancelled" is reported only
  when the user cancelled.
- Cached object ids are dropped on a removal event and when the connection is reset.
- A device that refuses write access is opened read-only.

## Operations in this version

| Operation      | Behaviour                                                                           |
| -------------- | ----------------------------------------------------------------------------------- |
| Browse         | Name, size, date, type. Empty when the phone is locked, with a hint to unlock it.   |
| Copy to disk   | Through the transfer queue with progress and cancel.                                |
| Copy to device | Same queue. Existing name: Skip or Auto-Rename.                                     |
| Open           | Copy to the session temp folder, then open under the existing `archive_open` rules. |

Not in this version: delete, rename and move on the device, overwrite on the device, editing in
place, sync, search, thumbnails, AI tools. Their commands are disabled in a device pane.

## Copy to disk

- Sanitise each name for Windows: separators, `..`, reserved names, control characters, trailing
  dots and spaces, alternate data streams. The final path must stay inside the target folder.
- Write to a temporary name in the target folder, check the size when the device reports one, then
  rename without replacing. Conflicts use the existing Skip / Overwrite / Auto-Rename dialog.
- Cancel, unplug or a full disk removes the temporary file and reports the item as failed.
- A target path over 259 characters is refused before the download.
- A copy from a folder that could not be listed completely is reported as failed for that folder,
  and nothing is written into such a folder on a device.
- Opened files carry a mark-of-the-web.

## Unplug

Device list refreshes on arrival and removal. A pane on a removed device shows "Device
disconnected" and offers to go home. Running transfers fail with that reason and never hang.

## Verification

- Unit tests with the mock: listing, duplicate names, hostile names, cancel, unplug mid-transfer,
  size mismatch, conflicts, and proof that existing commands refuse `mtp:` locations.
- Manual test by the owner with a real Android phone.
- Opus security review before merge.

## Limitations of this version

- Nothing can be dragged out of a device pane (the app's drag is the native Windows file drag,
  which needs files on disk). Use F5 / Copy. Dropping files onto a device pane copies them.
- Dates from the device are the local time the device reports, shown without time zone
  conversion. Files copied to a device get the date of the transfer.
- A device folder is not watched: it is listed again after a copy to it, on refresh, and when a
  device arrives or leaves.
- A folder on the device that already exists is merged into; files inside it are skipped or kept
  under a new name.
- An unfinished object that the device keeps after a cancelled copy stays there.
- One file that the device will not describe marks its whole folder as incomplete, so nothing can
  be copied into that folder.
- A reset or removal that happens between the check of an object id and its use is not caught
  (a window of microseconds).
- A device file named like a Windows short name (`LONGFI~1.TXT`) can match the short name of another
  file on disk. That file is replaced only after choosing Overwrite.
- The guard in front of the other commands looks at path-like argument values, not at object keys or
  at paths inside a JSON string. No command outside `portable_*` can reach a device, and
  `validate_path` refuses `mtp:` as a second layer.
- The guard also refuses any text argument that starts with `mtp:/` or `mtp:\`, for example a search
  for exactly that.
- A target folder swapped for a junction during a copy is followed for the items copied after the
  swap. That needs someone who can already write to the target folder.

## Manual test checklist (owner, Android phone)

1. No phone connected: Places shows no "Devices" group.
2. Connect the phone, locked. It appears under Devices; opening it shows no storage or an empty
   one. Nothing hangs.
3. Unlock, choose "File transfer". Refresh: the storages appear.
4. Browse into DCIM. Names, sizes and dates match the phone. Delete, rename, new folder, move and
   pack are disabled (menu, shortcuts, context menu).
5. Copy a photo and a folder to disk (F5). Content opens correctly. Copy again: the conflict
   dialog offers Skip, Overwrite, Overwrite older and Keep both.
6. Copy a file and a folder from disk to the phone. Check them on the phone. Copy again: only
   Skip and Keep both; nothing on the phone is overwritten.
7. Copy a large video each way and cancel in the queue panel: no partial file on disk
   (no `.ferrum-part-*`). On the phone, no broken file, or the queue entry names it.
8. Unplug during a copy each way: the item fails with "Device disconnected", the app stays
   responsive, the pane offers "Go to home folder", no partial file on disk.
9. Plug in again: the device returns without restarting Ferrum.
10. Open a photo from the phone (Enter): it opens in the default app. Open an `.apk` or another
    risky type: Ferrum asks first.

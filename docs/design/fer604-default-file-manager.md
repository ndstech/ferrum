# FER-604: Ferrum as the default file manager

Status: implemented (opt in). Code: `src-tauri/src/shell_integration/`, `src/lib/shellOpen.ts`,
Settings > Appearance "Use Ferrum as the default file manager", uninstall hook in
`src-tauri/windows/installer-hooks.nsh` (FER604 macros).

## Goal

Folders opened from other apps, and "Show in folder" (Chrome downloads, Telegram, ...), open in
Ferrum with the file selected. Turning the setting off, or uninstalling Ferrum, gives everything
back to Explorer.

## What Windows does (measured 2026-12-15, Windows 11 26300)

With a test verb set as the default of `HKCU\Software\Classes\Directory\shell` and `Drive\shell`:

| Call                                                                       | Result                                                                                                              |
| -------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------- |
| `ShellExecute` on a folder (double click on the desktop, `start <folder>`) | our verb runs with the folder in `%1`                                                                               |
| `SHOpenFolderAndSelectItems` on a file, no window for its folder           | our verb runs with the **folder** (not the file); the call then waits 20 s for a shell window and returns `E_ABORT` |
| Control Panel, Home (`Folder` class, virtual)                              | still Explorer                                                                                                      |
| `explorer.exe "<folder>"`                                                  | Explorer opens the folder itself, our verb is **not** called                                                        |

So `Directory` + `Drive` are enough, `Folder` must not be touched (virtual folders would come to
Ferrum as `::{GUID}`), and `explorer.exe "<path>"` is a loop-free fallback.

## Parts

1. **Registry (`registry.rs`)**: `<Class>\shell\Ferrum.Open\command` = `"<ferrum.exe>" --open "%1"`
   and `<Class>\shell` (default) = `Ferrum.Open` for `Directory` and `Drive`, HKCU only. The
   previous default is kept in `HKCU\Software\Ferrum\ShellIntegration\Prev<Class>`. Disable puts it
   back only while the default is still ours. Status: `on` / `off` / `partial` (ours in part, or
   another exe, e.g. a dev build); turning on again repairs.
2. **Open pipe (`open_pipe.rs`)**: `ferrum.exe --open X` first offers X to a running Ferrum over
   `\\.\pipe\ferrum-open-<user SID>` and exits when it is taken. Local only, current-user DACL,
   first instance owns the name; the client checks that the server runs the same exe and passes
   foreground rights with `AllowSetForegroundWindow`. One message = magic + one path.
3. **Shell windows (`shellwin.rs`)**, adapted from WinRust (MIT OR Apache-2.0): while the setting
   is on, the main window is registered in `IShellWindows` for the folders both panes show and for
   stand-ins (Downloads, Desktop, Documents, Pictures, Videos, Music), each under two ID lists
   (canonical and Chromium's trailing-separator spelling). The shell then calls
   `IShellView::SelectItem`, which queues a "reveal" request. Everything else returns E_NOTIMPL.
4. **Frontend (`shellOpen.ts`)**: requests are queued in the backend and pulled after the session
   is restored and on every `shell://open` event. A pane that already shows the folder is reused;
   otherwise the active pane navigates. A reveal selects the file.

## Security

- Every request (argv, pipe, `SelectItem`) is untrusted text: `target::normalize` accepts only
  `X:\...` and `\\server\share\...`, refuses device/verbatim namespaces, `::{GUID}`, control
  characters, `" < > | * ?` and paths over 32 767 characters. A request only navigates a pane;
  nothing is executed, written or deleted. A path Ferrum cannot show goes to
  `%SystemRoot%\explorer.exe "<path>"` (quotes are impossible inside the checked path).
- The pipe trusts the current user only (same SDDL as the fast-scan pipe); another program of the
  same user could at most make a pane navigate. A same-user client that holds the pipe open blocks
  later requests until it disconnects (not a privilege boundary).
- Registry writes are HKCU only; nothing is elevated. The uninstaller restores the keys in every
  hive loaded under `HKU` (all signed-in accounts, also when an admin approves UAC for a standard
  user); registry operations only, no exe started.
- The Explorer fallback runs at most once per path per 10 s, so a Windows build that routed
  `explorer.exe <path>` back through our verb could not start a process loop.
- `shellwin` holds no `RefCell` borrow across COM calls into explorer.exe (an STA call pumps
  messages); changes that arrive meanwhile are queued and the newest pane list wins.
- The pipe server cancels a read after 2 s (`CancelSynchronousIo`), so a client that connects and
  never writes cannot wedge it; clients retry while the single instance is busy.
- A test profile (`FERRUM_PROFILE_DIR`) neither forwards, serves the pipe, registers shell windows
  nor changes the registry.

## Limits

- A user who was not signed in during the uninstall keeps the verb, which then points at a missing
  `ferrum.exe`. Recovery (as that user):
  `reg delete HKCU\Software\Classes\Directory\shell\Ferrum.Open /f`,
  the same for `Drive`, and `reg delete HKCU\Software\Classes\Directory\shell /ve /f` (and
  `Drive`) when their default is still `Ferrum.Open`.
- If Ferrum cannot start at all (WebView2 broken), folders do not open until the setting is
  turned off or the recovery above is run.

- Win+E still opens Explorer (`Folder`/CLSID verbs are not touched on purpose).
- With Ferrum closed, "Show in folder" opens the folder in Ferrum; the file is selected only when
  Ferrum registers before the shell gives up (20 s), see the manual test in the PR.
- Double click on a folder inside an Explorer window may also start Ferrum (Explorer follows the
  default verb), as with other file-manager replacements.

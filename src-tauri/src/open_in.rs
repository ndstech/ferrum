//! FER-607: "Open in VS Code" and "Open terminal here as administrator".
//!
//! Security model:
//! - Programs are only looked up at fixed install locations, taken from the Windows known-folder
//!   API (not environment variables). PATH, the current directory and the browsed folder are never
//!   searched, and `code.cmd` is never run.
//! - The elevated terminal is only ever `cmd.exe` / Windows PowerShell from System32 or
//!   PowerShell 7 from Program Files: locations a normal user cannot write to. Windows Terminal is
//!   deliberately NOT elevated: `wt.exe` is a per-user app execution alias under LocalAppData, and
//!   an elevated Windows Terminal runs whatever command line the user-writable `settings.json`
//!   names as its profile.
//! - The backend shows the native confirmation itself; the webview cannot skip it.
//! - Neither command is part of the AI contract or of automation.
//!
//! How the folder reaches the elevated shell: an elevated process often starts in System32 and
//! ignores the requested working directory, so the shell has to change directory itself, and the
//! folder name (untrusted text) must never be read as code. See [`admin_parameters`].

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::domain::{ErrorCode, FsError};
use crate::shell_open::TerminalPref;

/// Most paths handed to VS Code in one call.
pub const MAX_VSCODE_PATHS: usize = 32;

const VSCODE_NOT_FOUND: &str = "Visual Studio Code is not installed (looked in the per-user and \
     Program Files install folders).";

const NETWORK_REFUSED: &str = "An administrator terminal cannot be opened on a network folder \
     (UNC path or mapped drive): network connections are usually not available to the elevated \
     session.";

/// The folders programs are looked up in. Production values come from [`system_roots`].
#[derive(Debug, Clone, Default)]
pub struct Roots {
    pub local_app_data: Option<PathBuf>,
    pub program_files: Option<PathBuf>,
    pub program_files_x86: Option<PathBuf>,
    pub system32: Option<PathBuf>,
}

#[cfg(windows)]
pub fn system_roots() -> Roots {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    use windows_sys::Win32::UI::Shell::{FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86};

    let mut buf = [0u16; 260];
    // SAFETY: `buf` is valid for the length passed.
    let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    let system32 = (len > 0 && len < buf.len())
        .then(|| PathBuf::from(std::ffi::OsString::from_wide(&buf[..len])));
    Roots {
        local_app_data: crate::profile::known_local_app_data(),
        program_files: crate::profile::known_folder(&FOLDERID_ProgramFiles),
        program_files_x86: crate::profile::known_folder(&FOLDERID_ProgramFilesX86),
        system32,
    }
}

#[cfg(not(windows))]
pub fn system_roots() -> Roots {
    Roots::default()
}

/// A regular file (not a folder, not a link).
fn is_regular_file(path: &Path) -> bool {
    path.is_absolute() && std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
}

// ── Open in VS Code ──────────────────────────────────────────────────────

/// `Code.exe` of the per-user install, else of a machine-wide one.
pub fn find_vscode(roots: &Roots) -> Option<PathBuf> {
    const DIR: &str = "Microsoft VS Code";
    [
        roots.local_app_data.as_ref().map(|r| r.join("Programs")),
        roots.program_files.clone(),
        roots.program_files_x86.clone(),
    ]
    .into_iter()
    .flatten()
    .map(|r| r.join(DIR).join("Code.exe"))
    .find(|p| is_regular_file(p))
}

/// The paths as VS Code gets them: existing drive or share paths only (so none can be read as an
/// option), at most [`MAX_VSCODE_PATHS`].
pub fn vscode_targets(paths: &[String]) -> Result<Vec<String>, FsError> {
    if paths.is_empty() {
        return Err(FsError::new(ErrorCode::InvalidPath, "Nothing to open"));
    }
    if paths.len() > MAX_VSCODE_PATHS {
        return Err(FsError::new(
            ErrorCode::Unsupported,
            format!("Select at most {MAX_VSCODE_PATHS} items to open in VS Code"),
        ));
    }
    paths
        .iter()
        .map(|p| crate::shell_open::external_target(p))
        .collect()
}

/// One argument per path and no flags: VS Code's Workspace Trust stays as the user set it.
pub fn vscode_command(code: &Path, targets: &[String]) -> Command {
    let mut c = Command::new(code);
    c.args(targets);
    // Inherited from a VS Code terminal this would turn Code.exe into plain Node and run the
    // first path as a script.
    c.env_remove("ELECTRON_RUN_AS_NODE");
    // Never start the program inside the browsed folder.
    if let Some(dir) = code.parent() {
        c.current_dir(dir);
    }
    c.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    c
}

pub fn open_in_vscode_with<S>(paths: &[String], roots: &Roots, spawn: S) -> Result<(), FsError>
where
    S: FnOnce(Command) -> Result<(), FsError>,
{
    let targets = vscode_targets(paths)?;
    let code =
        find_vscode(roots).ok_or_else(|| FsError::new(ErrorCode::NotFound, VSCODE_NOT_FOUND))?;
    spawn(vscode_command(&code, &targets))
}

pub fn open_in_vscode(paths: &[String]) -> Result<(), FsError> {
    open_in_vscode_with(paths, &system_roots(), |mut c| {
        c.spawn().map(|_| ()).map_err(FsError::from)
    })
}

// ── Administrator terminal ───────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdminShell {
    Cmd,
    WindowsPowerShell,
    PowerShell7,
}

impl AdminShell {
    pub fn label(self) -> &'static str {
        match self {
            Self::Cmd => "Command Prompt",
            Self::WindowsPowerShell => "Windows PowerShell",
            Self::PowerShell7 => "PowerShell 7",
        }
    }
}

/// Elevation candidates for the terminal preference, best first. Every one is in a machine-wide
/// location; `auto` and `wt` use PowerShell because Windows Terminal is never elevated.
pub fn admin_shell_candidates(pref: TerminalPref, roots: &Roots) -> Vec<(AdminShell, PathBuf)> {
    let system32 = roots.system32.as_ref();
    let cmd = system32.map(|s| (AdminShell::Cmd, s.join("cmd.exe")));
    let windows_ps = system32.map(|s| {
        (
            AdminShell::WindowsPowerShell,
            s.join("WindowsPowerShell")
                .join("v1.0")
                .join("powershell.exe"),
        )
    });
    let ps7 = roots.program_files.as_ref().map(|p| {
        (
            AdminShell::PowerShell7,
            p.join("PowerShell").join("7").join("pwsh.exe"),
        )
    });
    match pref {
        TerminalPref::Cmd => cmd.into_iter().collect(),
        TerminalPref::PowerShell => windows_ps.into_iter().collect(),
        TerminalPref::Auto | TerminalPref::WindowsTerminal => {
            ps7.into_iter().chain(windows_ps).collect()
        }
    }
}

/// The command line that makes the elevated shell change into `folder`.
///
/// PowerShell: the folder travels as base64 of its UTF-16 text, decoded inside the script and
/// given to `Set-Location -LiteralPath` as a value. The base64 alphabet (`A-Za-z0-9+/=`) cannot
/// end a single-quoted string, so no folder name can add code, and no escaping rule is relied on.
/// `-NoProfile` keeps the user-writable profile scripts out of the elevated session.
///
/// cmd: `cd /d "<folder>"`. Inside double quotes `& | < > ^ ( )` are plain text and a Windows path
/// cannot contain a quote; `/V:OFF` keeps `!` plain and `/D` skips the per-user AutoRun key. `%`
/// is expanded by cmd even inside quotes and cannot be escaped reliably on a command line, so such
/// a folder is refused.
pub fn admin_parameters(shell: AdminShell, folder: &str) -> Result<String, FsError> {
    use base64::Engine as _;
    if folder.chars().any(|c| c == '"' || c.is_control()) {
        return Err(
            FsError::new(ErrorCode::InvalidPath, "Path refused for safety").with_path(folder),
        );
    }
    match shell {
        AdminShell::Cmd => {
            if folder.contains('%') {
                return Err(FsError::new(
                    ErrorCode::Unsupported,
                    "Command Prompt cannot safely open a folder with '%' in its path as \
                     administrator. Choose PowerShell as the terminal in Settings.",
                )
                .with_path(folder));
            }
            Ok(format!("/D /V:OFF /K cd /d \"{folder}\""))
        }
        AdminShell::WindowsPowerShell | AdminShell::PowerShell7 => {
            let utf16: Vec<u8> = folder.encode_utf16().flat_map(u16::to_le_bytes).collect();
            let b64 = base64::engine::general_purpose::STANDARD.encode(utf16);
            Ok(format!(
                "-NoProfile -NoExit -Command \"try {{ Set-Location -LiteralPath \
                 ([Text.Encoding]::Unicode.GetString([Convert]::FromBase64String('{b64}'))) \
                 -ErrorAction Stop }} catch {{ Write-Warning 'Could not open the folder.'; \
                 Write-Warning $_ }}\""
            ))
        }
    }
}

#[cfg(windows)]
fn is_mapped_network_drive(path: &str) -> bool {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    const DRIVE_REMOTE: u32 = 4;
    let Some(drive) = path.get(..2) else {
        return false;
    };
    let root = crate::shell_open::to_wide(&format!("{drive}\\"));
    // SAFETY: NUL-terminated UTF-16.
    unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_REMOTE }
}

#[cfg(not(windows))]
fn is_mapped_network_drive(_path: &str) -> bool {
    false
}

/// The folder an administrator terminal may be opened in: an existing folder on a local drive.
pub fn admin_folder(path: &str) -> Result<String, FsError> {
    let network = || FsError::new(ErrorCode::Unsupported, NETWORK_REFUSED).with_path(path);
    // Judged on the text first, so a share is never even contacted.
    let spelled = path.replace('/', "\\");
    let is_unc = |p: &str| {
        p.strip_prefix(r"\\?\")
            .map(|r| r.get(..4).is_some_and(|h| h.eq_ignore_ascii_case(r"UNC\")))
            .unwrap_or_else(|| p.starts_with(r"\\") && !p.starts_with(r"\\."))
    };
    if is_unc(&spelled) {
        return Err(network());
    }
    let checked = crate::shell_open::external_target(path)?;
    if is_mapped_network_drive(&checked) {
        return Err(network());
    }
    // Unicode line and paragraph separators would break up the confirmation text.
    if checked.contains(['\u{2028}', '\u{2029}']) {
        return Err(
            FsError::new(ErrorCode::InvalidPath, "Path refused for safety").with_path(&checked),
        );
    }
    // Win32 drops trailing dots and spaces, so the shell would end up in a different folder.
    if checked.split('\\').any(|c| c.ends_with(['.', ' '])) {
        return Err(FsError::new(
            ErrorCode::Unsupported,
            "A folder name ending in a dot or space cannot be opened in a terminal",
        )
        .with_path(&checked));
    }
    let real = std::fs::canonicalize(&checked).map_err(|e| FsError::from(e).with_path(&checked))?;
    // A link to a share.
    if is_unc(&real.to_string_lossy()) {
        return Err(network());
    }
    if !real.is_dir() {
        return Err(FsError::new(ErrorCode::InvalidPath, "Not a folder").with_path(&checked));
    }
    Ok(checked)
}

/// What gets elevated. Built only by [`open_admin_terminal_with`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElevatedLaunch {
    pub program: PathBuf,
    pub parameters: String,
    /// System32: the start folder is never relied on (and is never the browsed folder).
    pub directory: PathBuf,
}

pub fn admin_confirm_text(shell: AdminShell, folder: &str, pref: TerminalPref) -> String {
    let note = match pref {
        TerminalPref::Auto | TerminalPref::WindowsTerminal => {
            "\nWindows Terminal is not used for administrator terminals."
        }
        _ => "",
    };
    format!(
        "Open a terminal as administrator?\n\nFolder: {folder}\nShell: {}{note}\n\n\
         The terminal gets administrator rights: commands typed in it can change the whole system.",
        shell.label()
    )
}

/// Core with injectable roots, confirmation and launcher.
pub fn open_admin_terminal_with<C, L>(
    cwd: &str,
    pref: TerminalPref,
    roots: &Roots,
    confirm: C,
    launch: L,
) -> Result<(), FsError>
where
    C: FnOnce(&str) -> Result<bool, FsError>,
    L: FnOnce(&ElevatedLaunch) -> Result<(), FsError>,
{
    let folder = admin_folder(cwd)?;
    let (shell, program) = admin_shell_candidates(pref, roots)
        .into_iter()
        .find(|(_, p)| is_regular_file(p))
        .ok_or_else(|| {
            FsError::new(
                ErrorCode::NotFound,
                "No terminal is available to open as administrator",
            )
        })?;
    let spec = ElevatedLaunch {
        parameters: admin_parameters(shell, &folder)?,
        directory: program.parent().map(Path::to_path_buf).unwrap_or_default(),
        program,
    };
    if !confirm(&admin_confirm_text(shell, &folder, pref))? {
        return Err(FsError::new(
            ErrorCode::Cancelled,
            "The operation was canceled by the user",
        )
        .with_path(&folder));
    }
    launch(&spec)
}

/// `runas` through ShellExecuteExW; a dismissed UAC prompt is `Cancelled` (the UI stays quiet).
#[cfg(windows)]
fn elevate(owner: isize, spec: &ElevatedLaunch) -> Result<(), FsError> {
    use crate::shell_open::to_wide;
    use windows_sys::Win32::UI::Shell::{
        SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    crate::shell_open::ensure_com_initialized();
    let verb = to_wide("runas");
    let program = spec.program.to_string_lossy().into_owned();
    let file = to_wide(&program);
    let parameters = to_wide(&spec.parameters);
    let directory = to_wide(&spec.directory.to_string_lossy());
    let mut sei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    sei.fMask = SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
    sei.hwnd = owner as _;
    sei.lpVerb = verb.as_ptr();
    sei.lpFile = file.as_ptr();
    sei.lpParameters = parameters.as_ptr();
    sei.lpDirectory = directory.as_ptr();
    sei.nShow = SW_SHOWNORMAL;
    // SAFETY: every pointer is a NUL-terminated buffer that outlives the call.
    if unsafe { ShellExecuteExW(&mut sei) } != 0 {
        return Ok(());
    }
    let code = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
    Err(crate::shell_open::se_err(code as isize, "runas", &program))
}

#[cfg(not(windows))]
fn elevate(_owner: isize, _spec: &ElevatedLaunch) -> Result<(), FsError> {
    Err(FsError::new(
        ErrorCode::Unsupported,
        "Administrator terminals are only available on Windows",
    ))
}

pub fn open_admin_terminal(owner: isize, cwd: &str, pref: TerminalPref) -> Result<(), FsError> {
    open_admin_terminal_with(
        cwd,
        pref,
        &system_roots(),
        |text| crate::native_dialog::confirm_or_busy(owner, "Open terminal as administrator", text),
        |spec| elevate(owner, spec),
    )
}

#[cfg(test)]
#[path = "open_in_tests.rs"]
mod tests;

//! Image viewer "E" key: open the shown image in the user's screenshot tool Jepret
//! (`jepret.exe --editor <file>`). Ferrum builds no editor.
//!
//! This module EXECUTES a program, so it is deliberately narrow:
//! - The file argument gets the same gates as other source paths (`check_clipboard_source`: string
//!   gate, no device names, no local-machine UNC, must exist) plus: a regular file (not a
//!   directory) with an image extension from the viewer's list.
//! - The program is NEVER taken from the webview. It is either `imageEditorPath` in `config.json`
//!   (read from disk by the backend; `save_prefs` from the webview always keeps the value on disk,
//!   like `rarExePath`, so a compromised webview cannot point it at another program) or a
//!   `jepret.exe` found in fixed install locations (`%LOCALAPPDATA%\Programs\Jepret`,
//!   `%ProgramFiles%\Jepret`, `%ProgramFiles(x86)%\Jepret`) and then the absolute directories of
//!   `PATH`. A configured path must be absolute, a local drive path (no UNC, no device namespace),
//!   end in `.exe` and be an existing regular file. If it is set but invalid, the call fails; it
//!   does not silently fall back to another program.
//! - The program is started with `std::process::Command` and exactly two arguments, `--editor`
//!   and the file path. No shell, no `cmd.exe`, no command line string built by hand, so
//!   metacharacters in a file name stay one argument. The path is absolute, so it can never be
//!   read as an option. The child is detached and is not waited for; the spawn runs on a blocking
//!   thread so the UI never waits for it.
//! - Relative `PATH` entries (which would mean the current directory) are ignored.

use crate::domain::{ErrorCode, FsError};
use std::path::{Path, PathBuf};

/// Image extensions the viewer can show (kept in step with `isViewableImage` in the frontend).
const IMAGE_EXTS: [&str; 10] = [
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "tif", "tiff", "svg",
];

/// File name of the editor looked up in the standard places.
const EDITOR_EXE: &str = "jepret.exe";

fn err(code: ErrorCode, message: impl Into<String>) -> FsError {
    FsError::new(code, message)
}

/// True when `name` ends in one of the viewer's image extensions.
pub fn has_image_extension(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| IMAGE_EXTS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Gate for the image to edit: the clipboard-source gates, a regular file, an image extension.
/// Returns the normalised path.
pub fn check_image_source(path: &str) -> Result<String, FsError> {
    let normalised = crate::ipc::check_clipboard_source(path, false)?;
    if !has_image_extension(&normalised) {
        return Err(err(
            ErrorCode::Unsupported,
            "This file type cannot be edited as an image",
        ));
    }
    match std::fs::metadata(&normalised) {
        Ok(m) if m.is_file() => Ok(normalised),
        Ok(_) => Err(err(ErrorCode::InvalidPath, "Not a file")),
        Err(e) => Err(FsError::from(e).with_path(normalised)),
    }
}

/// Gate for a configured editor program: absolute local drive path, `.exe`, existing file.
pub fn check_editor_exe(path: &str) -> Result<PathBuf, FsError> {
    let normalised = crate::path_guard::check_str(path)?;
    if normalised.starts_with(r"\\") {
        return Err(err(
            ErrorCode::InvalidPath,
            "The image editor must be on a local drive (no network or device path)",
        ));
    }
    if crate::path_guard::has_reserved_device_component(&normalised) {
        return Err(err(
            ErrorCode::InvalidPath,
            "Path contains a reserved Windows device name",
        ));
    }
    let p = PathBuf::from(&normalised);
    let is_exe = p
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
    if !is_exe {
        return Err(err(
            ErrorCode::InvalidPath,
            "The image editor path must end in .exe",
        ));
    }
    match std::fs::metadata(&p) {
        Ok(m) if m.is_file() => Ok(p),
        Ok(_) => Err(err(
            ErrorCode::InvalidPath,
            "The image editor is not a file",
        )),
        Err(_) => Err(err(
            ErrorCode::NotFound,
            format!("Image editor not found: {normalised}"),
        )),
    }
}

/// Where to look for Jepret, injected so the resolution is testable.
#[derive(Debug, Default, Clone)]
pub struct EditorEnv {
    pub local_app_data: Option<PathBuf>,
    pub program_files: Vec<PathBuf>,
    pub path_dirs: Vec<PathBuf>,
}

impl EditorEnv {
    /// The real environment of this process.
    pub fn from_process() -> Self {
        let var = |k: &str| std::env::var_os(k).map(PathBuf::from);
        Self {
            local_app_data: var("LOCALAPPDATA"),
            program_files: ["ProgramFiles", "ProgramFiles(x86)"]
                .iter()
                .filter_map(|k| var(k))
                .collect(),
            path_dirs: std::env::var_os("PATH")
                .map(|p| std::env::split_paths(&p).collect())
                .unwrap_or_default(),
        }
    }

    /// Candidate executables in lookup order (standard install folders, then PATH).
    fn candidates(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if let Some(d) = &self.local_app_data {
            out.push(d.join("Programs").join("Jepret").join(EDITOR_EXE));
        }
        for d in &self.program_files {
            out.push(d.join("Jepret").join(EDITOR_EXE));
        }
        for d in &self.path_dirs {
            out.push(d.join(EDITOR_EXE));
        }
        // Only absolute candidates: a relative entry would resolve against the current directory.
        out.retain(|p| p.is_absolute());
        out
    }
}

/// The program to start: `configured` (when set) must pass [`check_editor_exe`]; otherwise the
/// first existing regular `jepret.exe` among the standard places.
pub fn resolve_editor(configured: Option<&str>, env: &EditorEnv) -> Result<PathBuf, FsError> {
    if let Some(c) = configured.map(str::trim).filter(|c| !c.is_empty()) {
        return check_editor_exe(c);
    }
    env.candidates()
        .into_iter()
        .find(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file()))
        .ok_or_else(|| {
            err(
                ErrorCode::NotFound,
                "Jepret not found. Install it, or set \"imageEditorPath\" in config.json to the full path of its .exe",
            )
        })
}

/// Start `editor --editor <file>` detached. Exactly two arguments, no shell.
fn spawn_editor(editor: &Path, file: &str) -> Result<(), FsError> {
    let child = std::process::Command::new(editor)
        .arg("--editor")
        .arg(file)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| {
            err(
                ErrorCode::Io,
                format!("Could not start the image editor: {e}"),
            )
        })?;
    drop(child);
    Ok(())
}

/// Validate, resolve and start. Blocking (file system checks + spawn): call from a blocking thread.
pub fn open_in_editor(
    path: &str,
    configured: Option<&str>,
    env: &EditorEnv,
) -> Result<(), FsError> {
    let file = check_image_source(path)?;
    let editor = resolve_editor(configured, env)?;
    spawn_editor(&editor, &file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(p: &Path) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"x").unwrap();
    }

    #[test]
    fn image_extensions_are_case_insensitive_and_exact() {
        assert!(has_image_extension("a.PNG"));
        assert!(has_image_extension(r"C:\x\b.jpeg"));
        assert!(!has_image_extension("a.png.exe"));
        assert!(!has_image_extension("png"));
        assert!(!has_image_extension("a.txt"));
    }

    #[test]
    fn source_gates() {
        let d = tempfile::tempdir().unwrap();
        let img = d.path().join("a.png");
        touch(&img);
        assert!(check_image_source(img.to_str().unwrap()).is_ok());
        let txt = d.path().join("a.txt");
        touch(&txt);
        assert!(check_image_source(txt.to_str().unwrap()).is_err());
        let dir = d.path().join("folder.png");
        std::fs::create_dir_all(&dir).unwrap();
        assert!(check_image_source(dir.to_str().unwrap()).is_err());
        assert!(check_image_source(d.path().join("none.png").to_str().unwrap()).is_err());
        for bad in [
            "a.png",
            r"..\a.png",
            r"\\.\C:\a.png",
            "C:\\a.png\0",
            "C:a.png",
        ] {
            assert!(check_image_source(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn configured_editor_rules() {
        let d = tempfile::tempdir().unwrap();
        let exe = d.path().join("ed.exe");
        touch(&exe);
        assert_eq!(check_editor_exe(exe.to_str().unwrap()).unwrap(), exe);
        let bat = d.path().join("ed.bat");
        touch(&bat);
        assert!(check_editor_exe(bat.to_str().unwrap()).is_err());
        assert!(check_editor_exe("ed.exe").is_err());
        assert!(check_editor_exe(r"\\server\share\ed.exe").is_err());
        assert!(check_editor_exe(r"\\?\C:\ed.exe").is_err());
        assert!(check_editor_exe(d.path().join("missing.exe").to_str().unwrap()).is_err());
        let dir = d.path().join("dir.exe");
        std::fs::create_dir_all(&dir).unwrap();
        assert!(check_editor_exe(dir.to_str().unwrap()).is_err());
    }

    #[test]
    fn resolution_order_and_no_silent_fallback() {
        let d = tempfile::tempdir().unwrap();
        let local = d.path().join("local");
        let pf = d.path().join("pf");
        let onpath = d.path().join("bin");
        touch(&pf.join("Jepret").join(EDITOR_EXE));
        touch(&onpath.join(EDITOR_EXE));
        let env = EditorEnv {
            local_app_data: Some(local.clone()),
            program_files: vec![pf.clone()],
            path_dirs: vec![PathBuf::from("relative"), onpath.clone()],
        };
        // Program Files beats PATH.
        assert_eq!(
            resolve_editor(None, &env).unwrap(),
            pf.join("Jepret").join(EDITOR_EXE)
        );
        // LOCALAPPDATA beats Program Files.
        touch(&local.join("Programs").join("Jepret").join(EDITOR_EXE));
        assert_eq!(
            resolve_editor(Some("  "), &env).unwrap(),
            local.join("Programs").join("Jepret").join(EDITOR_EXE)
        );
        // Configured beats all; an invalid configured value fails instead of falling back.
        let mine = d.path().join("mine.exe");
        touch(&mine);
        assert_eq!(
            resolve_editor(Some(mine.to_str().unwrap()), &env).unwrap(),
            mine
        );
        assert!(resolve_editor(Some(d.path().join("no.exe").to_str().unwrap()), &env).is_err());
        // Nothing found.
        let e = resolve_editor(None, &EditorEnv::default()).unwrap_err();
        assert_eq!(e.code, ErrorCode::NotFound);
        assert!(e.message.contains("Jepret not found"));
    }

    #[test]
    fn relative_path_entries_are_ignored() {
        let env = EditorEnv {
            path_dirs: vec![PathBuf::from("."), PathBuf::from("bin")],
            ..Default::default()
        };
        assert!(env.candidates().is_empty());
    }
}

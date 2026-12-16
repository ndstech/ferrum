//! FER-604: what another process may ask Ferrum to show, and how the request is checked.
//!
//! Requests come from the command line (`ferrum.exe --open "<folder>"`, written by the shell
//! verb in `registry.rs`), from a second Ferrum process over the open pipe (`open_pipe.rs`) and
//! from the shell's `SelectItem` call (`shellwin.rs`). All of them are untrusted text. A request
//! only ever navigates a pane: nothing is executed, written or deleted.

/// Longest path accepted (Windows' own limit for wide paths).
pub const MAX_PATH_CHARS: usize = 32_767;

/// What the frontend does with a request.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OpenKind {
    /// Show this folder.
    Folder,
    /// Show the file's folder with the file selected.
    Reveal,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenRequest {
    pub path: String,
    pub kind: OpenKind,
}

/// Checks the text of a path request; the file system is not touched.
///
/// Accepted: `X:\...` (also `X:` and `X:/...`) and UNC `\\server\share\...`. Refused: relative
/// paths, device and verbatim namespaces (`\\.\`, `\\?\`), shell namespaces (`::{GUID}`),
/// characters Windows never allows in a path (`" < > | * ?`, control characters) and anything longer than [`MAX_PATH_CHARS`]. Surrounding quotes and blanks
/// are removed; forward slashes become backslashes.
pub fn normalize(raw: &str) -> Option<String> {
    let s = raw.trim().trim_matches('"').trim();
    if s.is_empty()
        || s.chars().count() > MAX_PATH_CHARS
        || s.chars()
            .any(|c| c.is_control() || matches!(c, '"' | '<' | '>' | '|' | '*' | '?'))
    {
        return None;
    }
    let s = s.replace('/', "\\");
    let b = s.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        if b.len() == 2 {
            return Some(format!("{s}\\"));
        }
        if b[2] != b'\\' {
            return None; // "C:foo" is relative to the drive's current folder
        }
        return Some(collapse_separators(&s, 2));
    }
    if let Some(rest) = s.strip_prefix("\\\\") {
        if rest.starts_with('.') || rest.starts_with('?') {
            return None;
        }
        let mut parts = rest.split('\\').filter(|p| !p.is_empty());
        let (Some(server), Some(_share)) = (parts.next(), parts.next()) else {
            return None;
        };
        if server.contains(':') {
            return None;
        }
        return Some(format!("\\\\{}", collapse_separators(rest, 0)));
    }
    None
}

/// Repeated separators after `from` become one; a trailing separator is kept only on a drive root.
fn collapse_separators(s: &str, from: usize) -> String {
    let (head, tail) = s.split_at(from);
    let mut out = String::with_capacity(s.len());
    out.push_str(head);
    let mut prev_sep = false;
    for c in tail.chars() {
        if c == '\\' {
            if !prev_sep {
                out.push(c);
            }
            prev_sep = true;
        } else {
            out.push(c);
            prev_sep = false;
        }
    }
    let root_len = if from == 2 { 3 } else { 0 };
    while out.len() > root_len.max(1) && out.ends_with('\\') {
        out.pop();
    }
    out
}

/// The path after `--open` in a command line, if any. Other arguments are ignored.
pub fn open_arg<I: IntoIterator<Item = String>>(args: I) -> Option<String> {
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        if a == "--open" {
            return it.next();
        }
        if let Some(rest) = a.strip_prefix("--open=") {
            return Some(rest.to_string());
        }
    }
    None
}

/// Folder key for comparisons: lower case, backslashes, no trailing separator except on a root.
pub fn dir_key(s: &str) -> String {
    let low = s.replace('/', "\\").to_lowercase();
    let trimmed = low.trim_end_matches('\\');
    if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
        format!("{trimmed}\\")
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_drive_and_unc_paths() {
        assert_eq!(normalize(r"C:\Users\a").as_deref(), Some(r"C:\Users\a"));
        assert_eq!(normalize(r#" "D:\x y\" "#).as_deref(), Some(r"D:\x y"));
        assert_eq!(normalize("c:").as_deref(), Some(r"c:\"));
        assert_eq!(normalize(r"C:\").as_deref(), Some(r"C:\"));
        assert_eq!(normalize("C:/a//b/").as_deref(), Some(r"C:\a\b"));
        assert_eq!(
            normalize(r"\\wsl.localhost\Ubuntu\home").as_deref(),
            Some(r"\\wsl.localhost\Ubuntu\home")
        );
        assert_eq!(normalize(r"\\srv\share\").as_deref(), Some(r"\\srv\share"));
        // The Drive verb gets `"C:\"`; the C runtime reads `\"` as a quote, so argv holds `C:"`.
        assert_eq!(normalize(r#"C:""#).as_deref(), Some(r"C:\"));
    }

    #[test]
    fn refuses_everything_else() {
        for bad in [
            "",
            "   ",
            "relative\\x",
            "C:foo",
            r"\\.\PhysicalDrive0",
            r"\\?\C:\x",
            r"\\?\UNC\srv\share",
            r"\\server",
            r"\\server\",
            "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}",
            "C:\\a\u{0}b",
            "C:\\a\nb",
            r"\\c:\x\y",
            r#"C:\a" --evil"#,
            r"C:\a*",
        ] {
            assert_eq!(normalize(bad), None, "{bad:?}");
        }
        let long = format!("C:\\{}", "a".repeat(MAX_PATH_CHARS));
        assert_eq!(normalize(&long), None);
    }

    #[test]
    fn finds_the_open_argument() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            open_arg(v(&["ferrum.exe", "--open", r"C:\x"])).as_deref(),
            Some(r"C:\x")
        );
        assert_eq!(
            open_arg(v(&["ferrum.exe", r"--open=D:\y"])).as_deref(),
            Some(r"D:\y")
        );
        assert_eq!(open_arg(v(&["ferrum.exe"])), None);
        assert_eq!(open_arg(v(&["ferrum.exe", "--open"])), None);
    }

    #[test]
    fn dir_keys_ignore_case_and_trailing_separators() {
        assert_eq!(dir_key(r"C:\"), r"c:\");
        assert_eq!(dir_key("c:/"), r"c:\");
        assert_eq!(dir_key(r"D:\Games\"), r"d:\games");
        assert_eq!(dir_key(r"\\Srv\Share\"), r"\\srv\share");
    }
}

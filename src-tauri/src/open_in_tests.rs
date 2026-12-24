//! FER-607 tests. Nothing here elevates, shows a dialog or starts VS Code; the only processes
//! started are hidden, non-elevated `cmd.exe` / `powershell.exe` that print the folder they
//! ended up in.

use super::*;
use std::cell::Cell;

fn touch(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, b"MZ").unwrap();
}

/// The long form of a test path (CI keeps `%TEMP%` under an 8.3 short name).
fn long(path: &Path) -> String {
    let full = std::fs::canonicalize(path).unwrap();
    let full = full.to_string_lossy();
    full.strip_prefix(r"\\?\").unwrap_or(&full).to_owned()
}

fn roots_in(dir: &Path) -> Roots {
    Roots {
        local_app_data: Some(dir.join("local")),
        program_files: Some(dir.join("pf")),
        program_files_x86: Some(dir.join("pf86")),
        system32: Some(dir.join("system32")),
    }
}

fn user_code(dir: &Path) -> PathBuf {
    dir.join(r"local\Programs\Microsoft VS Code\Code.exe")
}

#[test]
fn vscode_is_found_per_user_then_machine_wide() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = roots_in(tmp.path());
    assert_eq!(find_vscode(&roots), None);

    let x86 = tmp.path().join(r"pf86\Microsoft VS Code\Code.exe");
    touch(&x86);
    assert_eq!(find_vscode(&roots), Some(x86));
    let machine = tmp.path().join(r"pf\Microsoft VS Code\Code.exe");
    touch(&machine);
    assert_eq!(find_vscode(&roots), Some(machine));
    touch(&user_code(tmp.path()));
    assert_eq!(find_vscode(&roots), Some(user_code(tmp.path())));
}

#[test]
fn a_code_exe_elsewhere_or_a_folder_of_that_name_is_never_picked() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = roots_in(tmp.path());
    // The browsed folder, the roots themselves and a `bin` shim: none is a candidate.
    for stray in [
        r"browsed\Code.exe",
        r"browsed\Microsoft VS Code\Code.exe",
        r"local\Code.exe",
        r"pf\Code.exe",
        r"pf\Microsoft VS Code\bin\code.cmd",
    ] {
        touch(&tmp.path().join(stray));
    }
    assert_eq!(find_vscode(&roots), None);
    std::fs::create_dir_all(user_code(tmp.path())).unwrap();
    assert_eq!(find_vscode(&roots), None, "a folder named Code.exe");
    // Relative roots (current directory) are never accepted.
    let relative = Roots {
        program_files: Some(PathBuf::from("pf")),
        ..Roots::default()
    };
    assert_eq!(find_vscode(&relative), None);
}

#[test]
fn vscode_gets_each_path_as_one_argument_and_no_flags() {
    let tmp = tempfile::tempdir().unwrap();
    touch(&user_code(tmp.path()));
    let dir = tmp.path().join("-n --disable-workspace-trust & x");
    let file = dir.join("a b;c.txt");
    touch(&file);
    let paths = vec![long(&dir), long(&file)];
    let ran = Cell::new(false);
    open_in_vscode_with(&paths, &roots_in(tmp.path()), |c| {
        ran.set(true);
        assert_eq!(c.get_program(), user_code(tmp.path()).as_os_str());
        let args: Vec<_> = c.get_args().map(|a| a.to_string_lossy()).collect();
        assert_eq!(args, paths);
        assert_eq!(c.get_current_dir(), user_code(tmp.path()).parent());
        assert!(
            c.get_envs()
                .any(|(k, v)| k == "ELECTRON_RUN_AS_NODE" && v.is_none())
        );
        Ok(())
    })
    .unwrap();
    assert!(ran.get());
}

#[test]
fn vscode_refuses_options_missing_paths_too_many_and_no_install() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = roots_in(tmp.path());
    let never = |_: Command| -> Result<(), FsError> { panic!("must not start") };
    let here = long(tmp.path());

    let e = open_in_vscode_with(std::slice::from_ref(&here), &roots, never).unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound);
    assert!(e.message.contains("Visual Studio Code is not installed"));

    touch(&user_code(tmp.path()));
    for bad in [
        "--install-extension",
        "-n",
        "x.txt",
        r"\\?\GLOBALROOT\x",
        "",
    ] {
        let e = open_in_vscode_with(&[bad.to_owned()], &roots, never).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidPath, "{bad}");
    }
    assert!(open_in_vscode_with(&[], &roots, never).is_err());
    let many = vec![here.clone(); MAX_VSCODE_PATHS + 1];
    let e = open_in_vscode_with(&many, &roots, never).unwrap_err();
    assert_eq!(e.code, ErrorCode::Unsupported);
    assert!(vscode_targets(&many[..MAX_VSCODE_PATHS]).is_ok());
}

#[test]
fn elevated_candidates_are_only_in_machine_wide_locations() {
    let roots = Roots {
        local_app_data: Some(r"C:\Users\u\AppData\Local".into()),
        program_files: Some(r"C:\Program Files".into()),
        program_files_x86: Some(r"C:\Program Files (x86)".into()),
        system32: Some(r"C:\Windows\System32".into()),
    };
    let ps = r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe";
    let ps7 = r"C:\Program Files\PowerShell\7\pwsh.exe";
    let list = |pref| {
        admin_shell_candidates(pref, &roots)
            .into_iter()
            .map(|(_, p)| p.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(list(TerminalPref::Auto), [ps7, ps]);
    assert_eq!(list(TerminalPref::WindowsTerminal), [ps7, ps]);
    assert_eq!(list(TerminalPref::PowerShell), [ps]);
    assert_eq!(list(TerminalPref::Cmd), [r"C:\Windows\System32\cmd.exe"]);
    assert!(admin_shell_candidates(TerminalPref::Auto, &Roots::default()).is_empty());
}

#[cfg(windows)]
#[test]
fn the_real_roots_come_from_windows() {
    let roots = system_roots();
    let cmd = &admin_shell_candidates(TerminalPref::Cmd, &roots)[0].1;
    assert!(is_regular_file(cmd), "{cmd:?}");
    let ps = &admin_shell_candidates(TerminalPref::PowerShell, &roots)[0].1;
    assert!(is_regular_file(ps), "{ps:?}");
    assert!(roots.program_files.is_some() && roots.local_app_data.is_some());
}

#[test]
fn network_folders_are_refused_for_the_administrator_terminal() {
    for bad in [
        r"\\server\share",
        r"\\server\share\dir",
        "//server/share",
        r"\\?\UNC\server\share",
        r"\\localhost\C$\Windows",
    ] {
        let e = admin_folder(bad).unwrap_err();
        assert_eq!(e.code, ErrorCode::Unsupported, "{bad}");
        assert!(e.message.contains("network folder"), "{bad}");
    }
}

#[test]
fn only_an_existing_folder_is_accepted() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("a.txt");
    touch(&file);
    assert_eq!(
        admin_folder(&long(&file)).unwrap_err().code,
        ErrorCode::InvalidPath
    );
    let gone = format!(r"{}\gone", long(tmp.path()));
    assert_eq!(admin_folder(&gone).unwrap_err().code, ErrorCode::NotFound);
    assert_eq!(
        admin_folder("relative").unwrap_err().code,
        ErrorCode::InvalidPath
    );
    // A line separator could reshape the text of the confirmation dialog.
    let split = tmp.path().join("a\u{2028}Shell none");
    std::fs::create_dir(&split).unwrap();
    assert!(admin_folder(&long(&split)).is_err());
    // `dir.` resolves to `dir` in Win32: refused instead of opening another folder.
    let dotted = format!(r"{}.", long(tmp.path()));
    assert!(admin_folder(&dotted).is_err());
    assert_eq!(admin_folder(&long(tmp.path())).unwrap(), long(tmp.path()));
}

fn fake_shells(dir: &Path) -> Roots {
    let roots = roots_in(dir);
    for pref in [TerminalPref::Cmd, TerminalPref::PowerShell] {
        touch(&admin_shell_candidates(pref, &roots)[0].1);
    }
    roots
}

#[test]
fn a_declined_confirmation_launches_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = fake_shells(tmp.path());
    let folder = long(tmp.path());
    let asked = Cell::new(false);
    let e = open_admin_terminal_with(
        &folder,
        TerminalPref::Auto,
        &roots,
        |text| {
            asked.set(true);
            assert!(text.contains(&format!("Folder: {folder}\n")));
            assert!(text.contains("administrator rights"));
            assert!(text.contains("Windows PowerShell"));
            assert!(text.contains("Windows Terminal is not used"));
            Ok(false)
        },
        |_| panic!("must not launch"),
    )
    .unwrap_err();
    assert!(asked.get());
    assert_eq!(e.code, ErrorCode::Cancelled);

    // A busy dialog launches nothing either.
    let e = open_admin_terminal_with(
        &folder,
        TerminalPref::Cmd,
        &roots,
        |_| Err(FsError::new(ErrorCode::Busy, "busy")),
        |_| panic!("must not launch"),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::Busy);
}

#[test]
fn a_confirmed_terminal_is_launched_once_from_its_own_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = fake_shells(tmp.path());
    let folder = long(tmp.path());
    let launched = Cell::new(0);
    open_admin_terminal_with(
        &folder,
        TerminalPref::Cmd,
        &roots,
        |_| Ok(true),
        |spec| {
            launched.set(launched.get() + 1);
            let cmd = tmp.path().join(r"system32\cmd.exe");
            assert_eq!(spec.program, cmd);
            assert_eq!(Some(spec.directory.as_path()), cmd.parent());
            assert_eq!(spec.parameters, format!("/D /V:OFF /K cd /d \"{folder}\""));
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(launched.get(), 1);
}

#[test]
fn what_cannot_be_opened_safely_is_refused_before_asking() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = fake_shells(tmp.path());
    let percent = tmp.path().join("100% %TEMP%");
    std::fs::create_dir(&percent).unwrap();
    let never = |_: &str| -> Result<bool, FsError> { panic!("must not ask") };
    let e = open_admin_terminal_with(&long(&percent), TerminalPref::Cmd, &roots, never, |_| {
        panic!("must not launch")
    })
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::Unsupported);
    assert!(e.message.contains("PowerShell"));

    let e = open_admin_terminal_with(
        &long(&percent),
        TerminalPref::Cmd,
        &Roots::default(),
        never,
        |_| panic!("must not launch"),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound);

    for bad in ["C:\\a\" & calc", "C:\\a\ncalc"] {
        for shell in [AdminShell::Cmd, AdminShell::WindowsPowerShell] {
            assert!(admin_parameters(shell, bad).is_err(), "{bad:?}");
        }
    }
}

const HOSTILE: &[&str] = &[
    "plain",
    "with  two spaces",
    "a&b",
    "x & echo PWNED",
    "x && echo PWNED",
    "%PATH%",
    "100%",
    "!PATH!",
    "c^d^",
    "e;f",
    "$(Get-Date)",
    "$env TEMP $x",
    "back`tick`n",
    "it's",
    "a'; Write-Output PWNED; '",
    "curly \u{2018}\u{2019}\u{201A}\u{201B}; echo PWNED",
    "[brackets] [a-z]",
    "(paren) {brace}",
    "-NoProfile",
    "a,b=c @' #",
    "é 漢字",
];

#[cfg(windows)]
fn hidden(program: &Path, raw: &str) -> Vec<u8> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = Command::new(program)
        .raw_arg(raw)
        .current_dir(program.parent().unwrap())
        .stdin(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{raw}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

/// Every hostile folder, plus its spelling with a trailing backslash.
#[cfg(windows)]
fn hostile_folders(base: &Path) -> Vec<(String, String)> {
    HOSTILE
        .iter()
        .flat_map(|name| {
            let dir = base.join(name);
            std::fs::create_dir(&dir).unwrap();
            let expected = long(&dir);
            [
                (expected.clone(), expected.clone()),
                (format!("{expected}\\"), expected),
            ]
        })
        .collect()
}

/// Runs the exact cmd command line (with `/C` instead of `/K`) and prints where it ended up.
#[cfg(windows)]
#[test]
fn hostile_folder_names_are_only_ever_a_folder_for_cmd() {
    let tmp = tempfile::tempdir().unwrap();
    let cmd = admin_shell_candidates(TerminalPref::Cmd, &system_roots())[0]
        .1
        .clone();
    for (spelled, expected) in hostile_folders(tmp.path()) {
        if spelled.contains('%') {
            assert!(admin_parameters(AdminShell::Cmd, &spelled).is_err());
            continue;
        }
        let params = admin_parameters(AdminShell::Cmd, &spelled).unwrap();
        // `/U`: UTF-16 output for the built-in `cd`.
        let raw = format!("/U {} && cd", params.replacen("/K ", "/C ", 1));
        let out: Vec<u16> = hidden(&cmd, &raw)
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes(*b))
            .collect();
        let printed = String::from_utf16_lossy(&out);
        assert_eq!(
            printed
                .trim_end_matches(['\r', '\n'])
                .trim_end_matches('\\'),
            expected,
            "{spelled}"
        );
    }
}

/// Runs the exact PowerShell command line (without `-NoExit`) and prints where it ended up.
#[cfg(windows)]
#[test]
fn hostile_folder_names_are_only_ever_a_folder_for_powershell() {
    use base64::Engine as _;
    let tmp = tempfile::tempdir().unwrap();
    let ps = admin_shell_candidates(TerminalPref::PowerShell, &system_roots())[0]
        .1
        .clone();
    for (spelled, expected) in hostile_folders(tmp.path()) {
        let params = admin_parameters(AdminShell::WindowsPowerShell, &spelled).unwrap();
        let body = params
            .replacen("-NoExit ", "-NonInteractive ", 1)
            .strip_suffix('"')
            .unwrap()
            .to_owned();
        let raw = format!(
            "{body}; [Console]::Out.Write([Convert]::ToBase64String(\
             [Text.Encoding]::UTF8.GetBytes((Get-Location).ProviderPath)))\""
        );
        // Anything else printed (an injected command, a warning) breaks the decoding.
        let out = hidden(&ps, &raw);
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(out.trim_ascii())
            .unwrap_or_else(|e| panic!("{spelled}: {e}: {}", String::from_utf8_lossy(&out)));
        assert_eq!(
            String::from_utf8(bytes).unwrap().trim_end_matches('\\'),
            expected,
            "{spelled}"
        );
    }
}

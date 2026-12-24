//! All tests run on a fake bin inside a temp folder. Nothing here touches a real Recycle Bin.

use super::restore::{check_original_path, restore_with};
use super::*;
use std::cell::Cell;
use std::fs;
use tempfile::TempDir;

const SID: &str = "S-1-5-21-1111-2222-3333-1001";
const OTHER_SID: &str = "S-1-5-21-1111-2222-3333-1002";
const DELETED_MS: i64 = 1_700_000_000_000;

fn filetime() -> u64 {
    DELETED_MS as u64 * 10_000 + FILETIME_UNIX_EPOCH
}

fn header(version: u64, size: u64) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(version.to_le_bytes());
    out.extend(size.to_le_bytes());
    out.extend(filetime().to_le_bytes());
    out
}

fn v1(size: u64, path: &str) -> Vec<u8> {
    let mut out = header(1, size);
    let mut units: Vec<u16> = path.encode_utf16().collect();
    units.resize(260, 0);
    out.extend(units.iter().flat_map(|u| u.to_le_bytes()));
    out
}

fn v2(size: u64, path: &str) -> Vec<u8> {
    let mut out = header(2, size);
    let units: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
    out.extend((units.len() as u32).to_le_bytes());
    out.extend(units.iter().flat_map(|u| u.to_le_bytes()));
    out
}

struct Fake {
    _temp: TempDir,
    base: PathBuf,
    root: BinRoot,
    /// Restores touch the protected-folder set, which other tests change.
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl Fake {
    fn new() -> Fake {
        let lock = crate::protected_dirs::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let temp = TempDir::new().unwrap();
        // The long, link-free spelling (TEMP may be an 8.3 name).
        let base = fs::canonicalize(temp.path()).unwrap();
        let base = PathBuf::from(crate::path_guard::strip_verbatim(&base.to_string_lossy()));
        let root = BinRoot::new(&base, SID).unwrap();
        fs::create_dir_all(root.dir()).unwrap();
        Fake {
            _temp: temp,
            base,
            root,
            _lock: lock,
        }
    }

    fn roots(&self) -> [BinRoot; 1] {
        [self.root.clone()]
    }

    fn original(&self, relative: &str) -> String {
        self.base.join(relative).to_string_lossy().into_owned()
    }

    fn info(&self, suffix: &str) -> PathBuf {
        self.root.dir().join(format!("$I{suffix}"))
    }

    fn content(&self, suffix: &str) -> PathBuf {
        self.root.dir().join(format!("$R{suffix}"))
    }

    fn add_file(&self, suffix: &str, original: &str, content: &str) {
        fs::write(self.content(suffix), content).unwrap();
        fs::write(self.info(suffix), v2(content.len() as u64, original)).unwrap();
    }

    fn add_dir(&self, suffix: &str, original: &str, files: &[(&str, &str)]) {
        let dir = self.content(suffix);
        fs::create_dir(&dir).unwrap();
        for (name, text) in files {
            fs::write(dir.join(name), text).unwrap();
        }
        fs::write(self.info(suffix), v2(1, original)).unwrap();
    }

    fn ids(&self) -> Vec<String> {
        let mut entries = scan(&self.roots()).0;
        entries.sort_by(|a, b| a.content_path.cmp(&b.content_path));
        entries.into_iter().map(|e| e.id).collect()
    }

    fn restore(&self, ids: &[String], policy: Policy, conflicts: &[String]) -> RestoreReport {
        restore(&self.roots(), ids, None, policy, conflicts)
    }
}

/// `mklink /J` needs no privilege.
fn make_junction(link: &Path, target: &Path) {
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .expect("cmd runs");
    assert!(made.status.success(), "mklink /J failed");
}

fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).unwrap()
}

#[test]
fn parses_both_versions() {
    for data in [v1(42, r"C:\a\b.txt"), v2(42, r"C:\a\b.txt")] {
        let record = parse_info(&data).unwrap();
        assert_eq!(record.size, 42);
        assert_eq!(record.deleted_ms, DELETED_MS);
        assert_eq!(record.original_path, r"C:\a\b.txt");
    }
    let long = format!(r"C:\{}", "x".repeat(400));
    assert_eq!(parse_info(&v2(1, &long)).unwrap().original_path, long);
}

#[test]
fn rejects_truncated_oversized_and_garbage_records_without_panicking() {
    for data in [v1(1, r"C:\a"), v2(1, r"C:\a")] {
        for len in 0..data.len() {
            assert!(parse_info(&data[..len]).is_err(), "length {len}");
        }
        let mut longer = data.clone();
        longer.extend([0, 0]);
        assert_eq!(parse_info(&longer), Err(InfoError::Length));
    }
    assert_eq!(
        parse_info(&vec![2; MAX_INFO_LEN + 1]),
        Err(InfoError::TooLarge)
    );
    assert_eq!(parse_info(&header(3, 1)), Err(InfoError::Version));
    assert_eq!(parse_info(&[0xFF; 600]), Err(InfoError::Version));
    for count in [0u32, MAX_PATH_UNITS as u32 + 1, u32::MAX] {
        let mut data = header(2, 1);
        data.extend(count.to_le_bytes());
        data.extend([0u8; 8]);
        assert_eq!(parse_info(&data), Err(InfoError::Length), "{count}");
    }
    // No terminator, an embedded NUL, an empty path and a lone surrogate.
    let mut data = v2(1, r"C:\ab");
    let end = data.len();
    data[end - 2] = b'x';
    assert_eq!(parse_info(&data), Err(InfoError::Length));
    assert_eq!(parse_info(&v2(1, "C:\\a\0b")), Err(InfoError::Length));
    assert_eq!(parse_info(&v2(1, "")), Err(InfoError::Length));
    let mut data = v2(1, "ab");
    data[28..30].copy_from_slice(&0xD800u16.to_le_bytes());
    assert_eq!(parse_info(&data), Err(InfoError::Encoding));
    let mut data = header(1, 1);
    data.extend([1u8; 520]);
    assert_eq!(parse_info(&data), Err(InfoError::Length));
}

#[test]
fn entry_names_are_strict() {
    for good in ["$IAB12cd", "$IAB12cd.txt", "$IAB12cd.tar gz", "$IAB12cd.é"] {
        assert!(entry_suffix(good, "$I").is_some(), "{good}");
    }
    for bad in [
        "$I",
        "$IAB12c",
        "$IAB12cde",
        "$IAB12cd.",
        "$IAB12cd..",
        "$IAB12cd.a.b",
        "$IAB12cd.txt ",
        r"$IAB12cd.a\b",
        "$IAB12cd./..",
        "$IAB12cd:s",
        "$IAB12cd.x:s",
        "$I..AB12",
        r"$I..\..\x",
        "$IAB 2cd",
        "$RAB12cd",
        "desktop.ini",
    ] {
        assert!(entry_suffix(bad, "$I").is_none(), "{bad}");
    }
}

#[test]
fn lists_only_the_current_users_complete_entries() {
    let fake = Fake::new();
    let original = fake.original(r"docs\report.txt");
    fake.add_file("AAAAAA.txt", &original, "hello");
    fake.add_dir("BBBBBB", &fake.original("photos"), &[("a.jpg", "1")]);
    // Bad entries do not break the list.
    fs::write(fake.content("CCCCCC"), "x").unwrap();
    fs::write(fake.info("CCCCCC"), b"garbage").unwrap();
    fs::write(fake.content("DDDDDD"), "x").unwrap();
    fs::write(fake.info("DDDDDD"), vec![0; MAX_INFO_LEN + 10]).unwrap();
    fs::create_dir(fake.info("EEEEEE")).unwrap();
    fs::write(fake.content("EEEEEE"), "x").unwrap();
    // A record without content is not an entry.
    fs::write(fake.info("FFFFFF"), v2(1, r"C:\gone")).unwrap();
    // Another user's bin is never read.
    let other = fake.base.join("$Recycle.Bin").join(OTHER_SID);
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("$IZZZZZZ"), v2(1, r"C:\secret")).unwrap();
    fs::write(other.join("$RZZZZZZ"), "secret").unwrap();

    let listing = list(&fake.roots());
    assert_eq!(listing.unreadable, 3);
    let mut names: Vec<&str> = listing.entries.iter().map(|e| e.name.as_str()).collect();
    names.sort();
    assert_eq!(names, ["photos", "report.txt"]);
    let report = listing.entries.iter().find(|e| !e.is_dir).unwrap();
    assert_eq!(report.original_path, original);
    assert_eq!(report.original_dir, fake.original("docs"));
    assert_eq!(report.size, 5);
    assert_eq!(report.deleted_ms, DELETED_MS);
    // The id says nothing about where the entry is.
    assert_eq!(report.id.len(), 32);
    assert!(report.id.bytes().all(|b| b.is_ascii_hexdigit()));
}

#[test]
fn a_foreign_or_malformed_sid_and_a_linked_bin_folder_are_rejected() {
    for bad in ["", "S-1-", r"S-1-5\..\x", "S-1-5-21-..", "x", r"..\S-1-5"] {
        assert!(BinRoot::new(r"C:\", bad).is_none(), "{bad}");
    }
    let fake = Fake::new();
    fake.add_file("AAAAAA", &fake.original("a"), "a");
    let linked = fake.base.join("linked");
    fs::create_dir_all(linked.join("$Recycle.Bin")).unwrap();
    let root = BinRoot::new(&linked, SID).unwrap();
    make_junction(root.dir(), fake.root.dir());
    assert!(scan(&[root]).0.is_empty());
}

#[test]
fn unknown_ids_and_traversal_attempts_do_nothing() {
    let fake = Fake::new();
    let victim = fake.base.join("victim.txt");
    fs::write(&victim, "keep").unwrap();
    fake.add_file("AAAAAA", &fake.original("a"), "a");
    let ids = [
        "0".repeat(32),
        r"..\..\..\victim.txt".to_string(),
        victim.to_string_lossy().into_owned(),
        "$RAAAAAA".to_string(),
    ];
    let report = delete(&fake.roots(), &ids);
    assert_eq!((report.deleted, report.failed.len()), (0, 4));
    assert_eq!(fake.restore(&ids, Policy::Overwrite, &ids).failed.len(), 4);
    assert_eq!(read(&victim), "keep");
    assert!(fake.content("AAAAAA").exists());
}

#[test]
fn an_id_goes_stale_when_its_record_changes() {
    let fake = Fake::new();
    fake.add_file("AAAAAA", &fake.original("a"), "a");
    let ids = fake.ids();
    fake.add_file("AAAAAA", &fake.original("b"), "b");
    assert_eq!(delete(&fake.roots(), &ids).deleted, 0);
    assert!(fake.content("AAAAAA").exists());
}

#[test]
fn hostile_original_paths_are_rejected() {
    let volume = Path::new(r"C:\");
    assert!(check_original_path(r"C:\Users\u\a.txt", volume).is_ok());
    for bad in [
        r"D:\a.txt",
        r"C:\",
        r"C:a.txt",
        "a.txt",
        r"\a.txt",
        r"C:\x\..\..\Windows\evil.dll",
        r"C:\x\.\a",
        r"C:\x\\a",
        r"C:\x\ ..\a. ",
        r"C:\x\a.txt:stream",
        r"C:\x\nul",
        r"C:\x\COM1.txt",
        r"C:\x\a?b",
        r"C:\$Recycle.Bin\S-1-5-21\x",
        r"C:\System Volume Information\x",
        r"\\server\share\a",
        r"\\localhost\c$\a",
        r"\\?\C:\a",
        r"\\.\PhysicalDrive0",
        r"\??\C:\a",
    ] {
        assert!(check_original_path(bad, volume).is_err(), "{bad}");
    }
}

#[test]
fn a_hostile_original_path_is_not_restored() {
    let fake = Fake::new();
    let outside = format!(r"{}\docs\..\..\escaped.txt", fake.base.display());
    fake.add_file("AAAAAA", &outside, "x");
    let report = fake.restore(&fake.ids(), Policy::Overwrite, &fake.ids());
    assert_eq!((report.restored, report.failed.len()), (0, 1));
    assert!(fake.content("AAAAAA").exists() && fake.info("AAAAAA").exists());
    // The list still shows it, so it can be restored to a chosen folder.
    assert_eq!(list(&fake.roots()).entries[0].name, "escaped.txt");
}

#[test]
fn a_protected_folder_is_not_restored_into() {
    let fake = Fake::new();
    fake.add_file("AAAAAA", &fake.original(r"cfg\config.json"), "x");
    crate::protected_dirs::register([fake.base.join("cfg")]);
    let report = fake.restore(&fake.ids(), Policy::Skip, &[]);
    crate::protected_dirs::register(Vec::<PathBuf>::new());
    assert_eq!((report.restored, report.failed.len()), (0, 1));
    assert!(fake.content("AAAAAA").exists());
}

#[test]
fn restores_and_recreates_a_missing_parent() {
    let fake = Fake::new();
    let original = fake.original(r"gone\deeper\a.txt");
    fake.add_file("AAAAAA.txt", &original, "hello");
    let report = fake.restore(&fake.ids(), Policy::Skip, &[]);
    assert_eq!((report.restored, report.failed.len()), (1, 0));
    assert_eq!(read(&original), "hello");
    assert!(!fake.content("AAAAAA.txt").exists() && !fake.info("AAAAAA.txt").exists());
}

#[test]
fn a_conflict_is_never_overwritten_without_consent() {
    let fake = Fake::new();
    let original = fake.original("a.txt");
    fs::write(&original, "current").unwrap();
    fake.add_file("AAAAAA.txt", &original, "old");
    let ids = fake.ids();
    let plan = plan_restore(&fake.roots(), &ids, None);
    assert_eq!(plan.conflicts.len(), 1);
    assert_eq!(plan.conflicts[0].destination, original);

    // Skip, and Overwrite for a conflict the user never saw, both keep the file.
    for (policy, seen) in [(Policy::Skip, ids.as_slice()), (Policy::Overwrite, &[])] {
        let report = fake.restore(&ids, policy, seen);
        assert_eq!((report.restored, report.skipped), (0, 1));
        assert_eq!(read(&original), "current");
        assert!(fake.info("AAAAAA.txt").exists());
    }

    let report = fake.restore(&ids, Policy::Rename, &ids);
    assert_eq!((report.restored, report.renamed), (1, 1));
    assert_eq!(read(&original), "current");
    assert_eq!(read(fake.original("a (2).txt")), "old");
}

#[test]
fn overwrite_replaces_a_file_and_merges_a_folder() {
    let fake = Fake::new();
    fs::write(fake.original("a.txt"), "current").unwrap();
    fake.add_file("AAAAAA.txt", &fake.original("a.txt"), "old");
    fs::create_dir(fake.original("dir")).unwrap();
    fs::write(fake.original(r"dir\same.txt"), "current").unwrap();
    fs::write(fake.original(r"dir\mine.txt"), "mine").unwrap();
    fake.add_dir(
        "BBBBBB",
        &fake.original("dir"),
        &[("same.txt", "old"), ("back.txt", "back")],
    );
    let ids = fake.ids();
    let report = fake.restore(&ids, Policy::Overwrite, &ids);
    assert_eq!(report.restored, 2, "{:?}", report.failed);
    assert_eq!(read(fake.original("a.txt")), "old");
    assert_eq!(read(fake.original(r"dir\same.txt")), "old");
    assert_eq!(read(fake.original(r"dir\back.txt")), "back");
    assert_eq!(read(fake.original(r"dir\mine.txt")), "mine");
    assert_eq!(fs::read_dir(fake.root.dir()).unwrap().count(), 0);
}

#[test]
fn overwrite_refuses_a_file_over_a_folder() {
    let fake = Fake::new();
    fs::create_dir(fake.original("x")).unwrap();
    fake.add_file("AAAAAA", &fake.original("x"), "old");
    let ids = fake.ids();
    let report = fake.restore(&ids, Policy::Overwrite, &ids);
    assert_eq!((report.restored, report.failed.len()), (0, 1));
    assert!(fake.content("AAAAAA").exists() && fake.info("AAAAAA").exists());
}

#[test]
fn two_entries_of_one_path_do_not_replace_each_other() {
    let fake = Fake::new();
    let original = fake.original("a.txt");
    fake.add_file("AAAAAA.txt", &original, "one");
    fake.add_file("BBBBBB.txt", &original, "two");
    let ids = fake.ids();
    let plan = plan_restore(&fake.roots(), &ids, None);
    assert_eq!(plan.conflicts.len(), 1);
    let report = fake.restore(&ids, Policy::Overwrite, &[plan.conflicts[0].id.clone()]);
    assert_eq!(report.restored, 2);
    assert_eq!(read(&original), "one");
    assert_eq!(read(fake.original("a (2).txt")), "two");
}

#[cfg(windows)]
#[test]
fn the_record_is_kept_when_the_move_fails() {
    use std::os::windows::fs::OpenOptionsExt;
    let fake = Fake::new();
    fake.add_file("AAAAAA.txt", &fake.original("a.txt"), "old");
    let ids = fake.ids();
    // Held without delete sharing: it cannot be renamed.
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(fake.content("AAAAAA.txt"))
        .unwrap();
    let report = fake.restore(&ids, Policy::Skip, &[]);
    assert_eq!((report.restored, report.failed.len()), (0, 1));
    assert!(fake.info("AAAAAA.txt").exists());
    assert_eq!(delete(&fake.roots(), &ids).deleted, 0);
    assert!(fake.info("AAAAAA.txt").exists() && fake.content("AAAAAA.txt").exists());
    drop(held);
}

#[test]
fn restores_to_a_chosen_folder_on_this_and_on_another_volume() {
    for across in [false, true] {
        let fake = Fake::new();
        let target = fake.original("target");
        fs::create_dir(&target).unwrap();
        // The stored folder is irrelevant here, only the name is used.
        fake.add_dir("AAAAAA", r"Q:\elsewhere\photos", &[("a.jpg", "1")]);
        fake.add_file("BBBBBB.txt", r"Q:\elsewhere\b.txt", "bee");
        fs::write(Path::new(&target).join("b.txt"), "current").unwrap();
        let ids = fake.ids();
        let skip = restore_with(
            &fake.roots(),
            &ids,
            Some(&target),
            Policy::Skip,
            &ids,
            across,
        );
        assert_eq!((skip.restored, skip.skipped), (1, 1), "{:?}", skip.failed);
        assert!(fake.content("BBBBBB.txt").exists() && fake.info("BBBBBB.txt").exists());
        let left = fake.ids();
        let report = restore_with(
            &fake.roots(),
            &left,
            Some(&target),
            Policy::Rename,
            &left,
            across,
        );
        assert_eq!(report.restored, 1, "{:?}", report.failed);
        assert_eq!(read(Path::new(&target).join(r"photos\a.jpg")), "1");
        assert_eq!(read(Path::new(&target).join("b.txt")), "current");
        assert_eq!(read(Path::new(&target).join("b (2).txt")), "bee");
        assert_eq!(fs::read_dir(&target).unwrap().count(), 3, "no staging left");
        assert_eq!(fs::read_dir(fake.root.dir()).unwrap().count(), 0);
    }
}

#[test]
fn permanent_delete_removes_the_pair_and_never_follows_a_link() {
    let fake = Fake::new();
    let outside = fake.base.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep.txt"), "keep").unwrap();
    fake.add_dir("AAAAAA", &fake.original("dir"), &[("f", "1")]);
    make_junction(&fake.content("AAAAAA").join("j"), &outside);
    make_junction(&fake.content("BBBBBB"), &outside);
    fs::write(fake.info("BBBBBB"), v2(1, &fake.original("link"))).unwrap();
    fake.add_file("CCCCCC", &fake.original("stays"), "s");
    let ids = fake.ids();
    let report = delete(&fake.roots(), &ids[..2]);
    assert_eq!(report.deleted, 2, "{:?}", report.failed);
    assert_eq!(read(outside.join("keep.txt")), "keep");
    assert_eq!(fs::read_dir(fake.root.dir()).unwrap().count(), 2);
    assert!(fake.content("CCCCCC").exists());
}

#[test]
fn a_folder_is_restored_before_what_was_deleted_from_it() {
    let fake = Fake::new();
    fake.add_file("AAAAAA.txt", &fake.original(r"dir\early.txt"), "early");
    fake.add_dir("BBBBBB", &fake.original("dir"), &[("late.txt", "late")]);
    let report = fake.restore(&fake.ids(), Policy::Skip, &[]);
    assert_eq!(
        (report.restored, report.skipped),
        (2, 0),
        "{:?}",
        report.failed
    );
    assert_eq!(read(fake.original(r"dir\early.txt")), "early");
    assert_eq!(read(fake.original(r"dir\late.txt")), "late");
}

struct FakeShell {
    code: i32,
    emptied: Cell<u32>,
}

impl BinShell for FakeShell {
    fn empty_all(&self) -> i32 {
        self.emptied.set(self.emptied.get() + 1);
        self.code
    }
    fn changed(&self, _dir: &Path) {}
}

#[test]
fn empty_goes_through_the_seam_and_reports_failures() {
    let shell = |code| FakeShell {
        code,
        emptied: Cell::new(0),
    };
    for code in [0, HRESULT_ALREADY_EMPTY] {
        let fake = shell(code);
        assert!(empty(&fake).is_ok());
        assert_eq!(fake.emptied.get(), 1);
    }
    assert_eq!(empty(&shell(-2147024891)).unwrap_err().code, ErrorCode::Io);
}

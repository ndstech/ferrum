use super::commands::{device_policy, disk_sources, disk_target, list_entries};
use super::mock::{Mock, PHONE};
use super::transfer::{self, Outcome};
use super::worker::Worker;
use super::*;
use crate::copy_engine::ConflictPolicy;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

fn setup() -> (Mock, String, Portable, String) {
    let (mock, storage) = Mock::new();
    let portable = Portable::new(Arc::new(mock.clone()));
    let device = portable.devices().unwrap().remove(0);
    let folder = location::join(&device.path, "Internal storage");
    (mock, storage, portable, folder)
}

fn never() -> CancelToken {
    CancelToken::default()
}

fn list(portable: &Portable, path: &str) -> Vec<commands::PortableEntry> {
    list_entries(portable, path, &never()).unwrap().entries
}

fn id_of(portable: &Portable, folder: &str, name: &str) -> String {
    list(portable, folder)
        .into_iter()
        .find(|e| e.name == name)
        .unwrap_or_else(|| panic!("no {name}"))
        .id
}

fn pull(
    portable: &Portable,
    ids: &[String],
    target: &Path,
    policy: ConflictPolicy,
    cancel: &CancelToken,
) -> Outcome {
    transfer::copy_from_device(portable, ids, false, target, policy, cancel, &|_| {})
}

fn push(
    portable: &Portable,
    sources: &[&Path],
    target: &str,
    policy: ConflictPolicy,
    cancel: &CancelToken,
) -> Outcome {
    let sources: Vec<String> = sources
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    transfer::copy_to_device(portable, &sources, target, policy, cancel, &|_| {})
}

/// Every file below `dir` as (relative path, content).
fn files(dir: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let rel = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                out.push((rel, std::fs::read(&path).unwrap()));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

fn names_in(state: &mock::State, parent: &str) -> Vec<String> {
    let mut names: Vec<String> = state
        .objects
        .iter()
        .filter(|o| o.parent == parent)
        .map(|o| o.name.clone())
        .collect();
    names.sort();
    names
}

// ── Locations and names ─────────────────────────────────────────────────

#[test]
fn location_parser_is_strict() {
    let loc = location::parse(r"mtp:\\dab\Internal storage\DCIM\").unwrap();
    assert_eq!(loc.device, "dab");
    assert_eq!(loc.segments, ["Internal storage", "DCIM"]);
    assert!(location::parse(r"mtp:\\dab").unwrap().segments.is_empty());
    for bad in [
        r"mtp:\\",
        r"mtp:\dab",
        r"C:\x",
        r"mtp:\\d.b\x",
        r"mtp:\\dab\..\x",
        r"mtp:\\dab\.\x",
        r"mtp:\\dab\\x",
        r"mtp:\\dab\a/b",
        "mtp:\\\\dab\\a\u{1}",
    ] {
        assert!(location::parse(bad).is_none(), "{bad:?}");
    }
    let deep = format!(r"mtp:\\dab{}", r"\a".repeat(MAX_DEPTH + 1));
    assert!(location::parse(&deep).is_none());
}

#[test]
fn hostile_names_become_one_legal_component() {
    for (raw, expected) in [
        (r"..\..\evil.exe", ".._.._evil.exe"),
        ("a/b", "a_b"),
        ("..", "_"),
        (".", "_"),
        ("...", "_"),
        ("", "_"),
        ("   ", "_"),
        ("photo.jpg:hidden", "photo.jpg_hidden"),
        ("run.exe. . ", "run.exe"),
        ("CON", "_CON"),
        ("nul.txt", "_nul.txt"),
        ("com1.", "_com1"),
        ("a\0b\nc", "a_b_c"),
        ("x\u{202E}gpj.exe", "x_gpj.exe"),
        ("<a>|b?*\"", "_a__b___"),
        ("ordinary (1).jpg", "ordinary (1).jpg"),
    ] {
        assert_eq!(names::sanitise(raw), expected, "{raw:?}");
    }
    let long = format!("{}.jpeg", "é".repeat(5000));
    let short = names::sanitise(&long);
    assert!(short.encode_utf16().count() <= MAX_NAME_UNITS);
    let long = format!("{}.jpeg", "a".repeat(600));
    let short = names::sanitise(&long);
    assert_eq!(short.len(), MAX_NAME_UNITS);
    assert!(short.ends_with(".jpeg"));
    assert!(names::numbered(&short, 12).encode_utf16().count() <= MAX_NAME_UNITS);
}

#[test]
fn equal_names_after_sanitising_stay_distinct() {
    let mut taken = std::collections::HashSet::new();
    assert_eq!(names::unique("a_b.txt", &mut taken), "a_b.txt");
    assert_eq!(names::unique("A_B.TXT", &mut taken), "A_B (2).TXT");
    assert_eq!(names::unique("a_b.txt", &mut taken), "a_b (3).txt");
}

// ── Listing ─────────────────────────────────────────────────────────────

#[test]
fn listing_untrusted_objects() {
    let (mock, storage, portable, folder) = setup();
    {
        let mut s = mock.lock();
        s.add(&storage, "a:b", Some(b"1"));
        s.add(&storage, "a?b", Some(b"22"));
        s.add(&storage, "a_b", Some(b"333"));
        let weird = s.add(&storage, "big", Some(b""));
        s.object(&weird).size = Some(u64::MAX);
        s.object(&weird).modified_ms = i64::MIN;
        // A storage-level file next to the storage is not shown at the device level.
        s.add(ROOT_OBJECT, "not-a-folder", Some(b""));
    }
    let rows = list(&portable, &folder);
    let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["a_b", "a_b (2)", "a_b (3)", "big"]);
    assert_eq!(rows[3].size, (1 << 53) - 1);
    assert_eq!(rows[3].modified_ms, 0);
    for row in &rows {
        assert_eq!(row.path, format!("{folder}\\{}", row.name));
        assert!(
            !row.id.contains('w'),
            "the object id does not leave: {}",
            row.id
        );
    }
    let device = location::root_of(&portable.devices().unwrap()[0].id);
    assert_eq!(list(&portable, &device).len(), 1);
    // The PnP id (with its serial number) never leaves the backend.
    let dto = serde_json::to_string(&portable.devices().unwrap()).unwrap();
    assert!(!dto.contains("serial-secret"), "{dto}");
    assert!(PHONE.contains("serial-secret"));
}

#[test]
fn rows_keep_their_name_and_id_while_the_object_stays() {
    let (mock, storage, portable, folder) = setup();
    let first = mock.lock().add(&storage, "x.txt", Some(b"first"));
    mock.lock().add(&storage, "x.txt", Some(b"second"));
    let before = list(&portable, &folder);
    mock.lock().objects.retain(|o| o.id != first);
    let after = list(&portable, &folder);
    assert_eq!(after[0].name, "x (2).txt");
    assert_eq!(after[0].id, before[1].id);
    assert!(
        portable.node(&before[0].id).is_none(),
        "gone rows are forgotten"
    );
}

#[test]
fn friendly_names_are_bounded_and_clean() {
    let (mock, _, portable, _) = setup();
    mock.lock().device_name = format!("\u{202E}Phone\n{}", "x".repeat(10_000));
    let name = portable.devices().unwrap()[0].name.clone();
    assert!(name.starts_with("Phone"));
    assert!(name.chars().count() <= 80);
    mock.lock().device_name = "\u{200B}".to_string();
    assert_eq!(portable.devices().unwrap()[0].name, "Portable device");
}

#[test]
fn a_removed_device_is_reported_as_disconnected() {
    let (mock, _, portable, folder) = setup();
    list(&portable, &folder);
    mock.lock().plugged = false;
    let error = list_entries(&portable, &folder, &never()).unwrap_err();
    assert_eq!(error.message, DISCONNECTED);
    assert!(portable.devices().unwrap().is_empty());
}

#[test]
fn a_cancelled_listing_stops() {
    let (_, _, portable, folder) = setup();
    let cancel = never();
    cancel.cancel();
    let error = list_entries(&portable, &folder, &cancel).unwrap_err();
    assert_eq!(error.code, ErrorCode::Cancelled);
}

#[test]
fn a_folder_cycle_ends() {
    let (mock, storage, portable, folder) = setup();
    {
        let mut s = mock.lock();
        let a = s.add(&storage, "a", None);
        let b = s.add(&a, "b", None);
        let mut again = s.object(&a).clone();
        again.parent = b;
        s.objects.push(again);
    }
    let id = id_of(&portable, &folder, "a");
    let walked = transfer::walk(&portable, &[id], false, &never()).unwrap();
    assert!(!walked.failures.is_empty());
}

// ── Copy to disk ────────────────────────────────────────────────────────

#[test]
fn folders_copy_to_disk_and_stay_inside_the_target() {
    let (mock, storage, portable, folder) = setup();
    {
        let mut s = mock.lock();
        let dcim = s.add(&storage, "DCIM", None);
        s.add(&dcim, r"..\..\escape.txt", Some(b"hostile"));
        s.add(&dcim, "a:b", Some(b"one"));
        s.add(&dcim, "a*b", Some(b"two"));
        let camera = s.add(&dcim, "Camera", None);
        s.add(&camera, "photo.jpg", Some(b"0123456789"));
        s.add(&camera, "empty", Some(b""));
    }
    let target = tempfile::tempdir().unwrap();
    let inner = target.path().join("in");
    std::fs::create_dir(&inner).unwrap();
    let ids = [id_of(&portable, &folder, "DCIM")];
    let mut seen = Vec::new();
    let outcome = {
        let progress = std::sync::Mutex::new(Vec::new());
        let o = transfer::copy_from_device(
            &portable,
            &ids,
            false,
            &inner,
            ConflictPolicy::Ask,
            &never(),
            &|p| {
                progress
                    .lock()
                    .unwrap()
                    .push((p.processed_bytes, p.total_bytes))
            },
        );
        seen.extend(progress.into_inner().unwrap());
        o
    };
    assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
    assert_eq!((outcome.copied_files, outcome.copied_bytes), (5, 23));
    assert_eq!(seen.last(), Some(&(23, Some(23))));
    assert_eq!(
        files(target.path()),
        [
            (r"in\DCIM\.._.._escape.txt".to_string(), b"hostile".to_vec()),
            (r"in\DCIM\Camera\empty".to_string(), Vec::new()),
            (
                r"in\DCIM\Camera\photo.jpg".to_string(),
                b"0123456789".to_vec()
            ),
            (r"in\DCIM\a_b".to_string(), b"one".to_vec()),
            (r"in\DCIM\a_b (2)".to_string(), b"two".to_vec()),
        ]
    );
    let written = std::fs::metadata(inner.join(r"DCIM\Camera\photo.jpg")).unwrap();
    let ms = written
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    assert_eq!(ms.as_millis(), 1_700_000_000_000);
}

fn one_file(data: &[u8]) -> (Mock, Portable, String, Vec<String>, tempfile::TempDir) {
    let (mock, storage, portable, folder) = setup();
    let object = mock.lock().add(&storage, "file.bin", Some(data));
    let ids = vec![id_of(&portable, &folder, "file.bin")];
    (mock, portable, object, ids, tempfile::tempdir().unwrap())
}

#[test]
fn cancel_and_unplug_and_errors_leave_no_file() {
    for case in 0..4 {
        let (mock, portable, _, ids, target) = one_file(&[7; 64]);
        let cancel = never();
        {
            let mut s = mock.lock();
            s.faults.after_bytes = 8;
            match case {
                0 => s.faults.cancel = Some(cancel.clone()),
                1 => s.faults.unplug = true,
                2 => s.faults.fail = Some(PortError::Timeout),
                _ => s.faults.fail = Some(PortError::Full),
            }
        }
        let outcome = pull(&portable, &ids, target.path(), ConflictPolicy::Ask, &cancel);
        assert!(files(target.path()).is_empty(), "case {case}");
        assert_eq!(outcome.copied_files, 0);
        match case {
            0 => assert!(outcome.cancelled),
            1 => assert_eq!(outcome.failures[0].message, DISCONNECTED),
            _ => assert_eq!(outcome.failures.len(), 1),
        }
    }
}

#[test]
fn a_size_mismatch_leaves_no_file() {
    for reported in [3, 100] {
        let (mock, portable, object, _, target) = one_file(b"0123456789");
        mock.lock().object(&object).size = Some(reported);
        let folder = location::join(&portable.devices().unwrap()[0].path, "Internal storage");
        let ids = [id_of(&portable, &folder, "file.bin")];
        let outcome = pull(
            &portable,
            &ids,
            target.path(),
            ConflictPolicy::Ask,
            &never(),
        );
        assert_eq!(outcome.failures.len(), 1, "{reported}");
        assert!(files(target.path()).is_empty());
    }
}

#[test]
fn conflicts_follow_the_policy() {
    let cases: [(ConflictPolicy, &[(&str, &str)]); 5] = [
        (ConflictPolicy::Ask, &[("file.bin", "old")]),
        (ConflictPolicy::Skip, &[("file.bin", "old")]),
        (
            ConflictPolicy::RenameAuto,
            &[("file (2).bin", "new"), ("file.bin", "old")],
        ),
        (ConflictPolicy::Overwrite, &[("file.bin", "new")]),
        // The file on disk is newer than the device's.
        (ConflictPolicy::OverwriteOlder, &[("file.bin", "old")]),
    ];
    for (policy, expected) in cases {
        let (_mock, portable, _, ids, target) = one_file(b"new");
        std::fs::write(target.path().join("file.bin"), b"old").unwrap();
        let walked = transfer::walk(&portable, &ids, false, &never()).unwrap();
        assert_eq!(
            transfer::plan_from(&walked, target.path()).conflicts.len(),
            1
        );
        let outcome = pull(&portable, &ids, target.path(), policy, &never());
        let got: Vec<(String, String)> = files(target.path())
            .into_iter()
            .map(|(n, d)| (n, String::from_utf8(d).unwrap()))
            .collect();
        let expected: Vec<(String, String)> = expected
            .iter()
            .map(|(n, d)| (n.to_string(), d.to_string()))
            .collect();
        assert_eq!(got, expected, "{policy:?}");
        assert_eq!(
            outcome.failures.len(),
            usize::from(policy == ConflictPolicy::Ask)
        );
    }
}

#[test]
fn a_folder_is_never_replaced_by_a_file() {
    let (_mock, portable, _, ids, target) = one_file(b"new");
    std::fs::create_dir(target.path().join("file.bin")).unwrap();
    let outcome = pull(
        &portable,
        &ids,
        target.path(),
        ConflictPolicy::Overwrite,
        &never(),
    );
    assert_eq!(outcome.failures.len(), 1);
    assert!(target.path().join("file.bin").is_dir());
}

#[cfg(windows)]
#[test]
fn a_junction_in_the_target_is_not_followed() {
    let (mock, storage, portable, folder) = setup();
    let dir = mock.lock().add(&storage, "DCIM", None);
    mock.lock().add(&dir, "photo.jpg", Some(b"data"));
    let target = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let link = target.path().join("DCIM");
    let status = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(&link)
        .arg(outside.path())
        .output()
        .unwrap();
    assert!(status.status.success());
    let ids = [id_of(&portable, &folder, "DCIM")];
    let outcome = pull(
        &portable,
        &ids,
        target.path(),
        ConflictPolicy::Overwrite,
        &never(),
    );
    assert_eq!(outcome.failures.len(), 1);
    assert!(files(outside.path()).is_empty());
    std::fs::remove_dir(link).unwrap();
}

#[test]
fn the_target_passes_the_normal_copy_gates() {
    let _lock = crate::protected_dirs::TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (mock, storage, portable, folder) = setup();
    let dir = mock.lock().add(&storage, "settings", None);
    mock.lock().add(&dir, "config.json", Some(b"{}"));
    let base = tempfile::tempdir().unwrap();
    let protected = base.path().join("settings");
    std::fs::create_dir(&protected).unwrap();
    crate::protected_dirs::register([protected.clone()]);

    assert!(disk_target(&protected.to_string_lossy()).is_err());
    // The device folder's name reaches the protected folder from its parent.
    let ids = [id_of(&portable, &folder, "settings")];
    let outcome = pull(
        &portable,
        &ids,
        base.path(),
        ConflictPolicy::Overwrite,
        &never(),
    );
    assert_eq!(outcome.failures.len(), 1);
    assert!(files(base.path()).is_empty());
    crate::protected_dirs::register(Vec::<std::path::PathBuf>::new());

    for bad in [
        r"\\.\C:",
        r"\\localhost\C$\x",
        r"C:\x:ads",
        r"C:\x\CON",
        &folder,
    ] {
        assert!(disk_target(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_full_disk_removes_nothing_but_reports() {
    struct Full;
    impl std::io::Write for Full {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::StorageFull.into())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let (_mock, portable, _, ids, _target) = one_file(b"data");
    let node = portable.node(&ids[0]).unwrap();
    let error =
        transfer::receive(&portable, &node, &mut Full, 100, &never(), &mut |_| {}).unwrap_err();
    assert_eq!(error.message, "The disk is full");
}

// ── Copy to device ──────────────────────────────────────────────────────

fn source_tree() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let album = dir.path().join("album");
    std::fs::create_dir_all(album.join("sub")).unwrap();
    std::fs::write(album.join("a.txt"), b"alpha").unwrap();
    std::fs::write(album.join("sub").join("b.bin"), vec![9u8; 10_000]).unwrap();
    std::fs::write(album.join("sub").join("empty"), b"").unwrap();
    dir
}

#[test]
fn folders_copy_to_the_device_and_nothing_is_overwritten() {
    let (mock, storage, portable, folder) = setup();
    let source = source_tree();
    let album = source.path().join("album");
    let outcome = push(&portable, &[&album], &folder, ConflictPolicy::Ask, &never());
    assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
    assert_eq!(outcome.copied_files, 3);
    let (album_id, sub_id) = {
        let s = mock.lock();
        let album_id = s.find(&storage, "album").unwrap().id.clone();
        let sub_id = s.find(&album_id, "sub").unwrap().id.clone();
        assert_eq!(s.find(&album_id, "a.txt").unwrap().data, b"alpha");
        assert_eq!(s.find(&sub_id, "b.bin").unwrap().data.len(), 10_000);
        (album_id, sub_id)
    };

    let walk = transfer::walk_local(&[album.to_string_lossy().into_owned()], &never()).unwrap();
    let plan = transfer::plan_to(&portable, &walk, &folder, &never()).unwrap();
    assert_eq!((plan.total_files, plan.conflicts.len()), (3, 3));

    std::fs::write(album.join("a.txt"), b"changed").unwrap();
    let skipped = push(
        &portable,
        &[&album],
        &folder,
        ConflictPolicy::Skip,
        &never(),
    );
    assert_eq!((skipped.copied_files, skipped.skipped), (0, 3));
    let asked = push(&portable, &[&album], &folder, ConflictPolicy::Ask, &never());
    assert_eq!((asked.copied_files, asked.failures.len()), (0, 3));
    let kept = push(
        &portable,
        &[&album],
        &folder,
        ConflictPolicy::RenameAuto,
        &never(),
    );
    assert_eq!(kept.copied_files, 3);
    let s = mock.lock();
    assert_eq!(s.find(&album_id, "a.txt").unwrap().data, b"alpha");
    assert_eq!(s.find(&album_id, "a (2).txt").unwrap().data, b"changed");
    assert_eq!(
        names_in(&s, &sub_id),
        ["b (2).bin", "b.bin", "empty", "empty (2)"].map(str::to_string)
    );
    for policy in ["overwrite", "overwriteOlder", "other"] {
        assert!(device_policy(policy).is_err(), "{policy}");
    }
}

#[test]
fn cancel_and_unplug_leave_no_object_on_the_device() {
    for case in 0..3 {
        let (mock, storage, portable, folder) = setup();
        let source = tempfile::tempdir().unwrap();
        let file = source.path().join("big.bin");
        std::fs::write(&file, vec![1u8; 100_000]).unwrap();
        let cancel = never();
        {
            let mut s = mock.lock();
            s.faults.after_bytes = 8_000;
            match case {
                0 => s.faults.cancel = Some(cancel.clone()),
                1 => s.faults.unplug = true,
                _ => s.faults.fail = Some(PortError::Full),
            }
        }
        let outcome = push(&portable, &[&file], &folder, ConflictPolicy::Ask, &cancel);
        assert_eq!(outcome.copied_files, 0, "case {case}");
        let s = mock.lock();
        match case {
            0 => {
                assert!(outcome.cancelled);
                assert!(outcome.failures.is_empty());
            }
            // N5: the cause first, the note about the object after it.
            1 => {
                assert_eq!(outcome.failures[0].message, DISCONNECTED);
                assert!(outcome.failures[1].message.contains("could not be checked"));
            }
            _ => assert_eq!(outcome.failures[0].message, "The device storage is full"),
        }
        // Cancelling the stream drops the object; an unplugged device cannot.
        if case != 1 {
            assert!(names_in(&s, &storage).is_empty(), "case {case}");
        }
    }
}

// ── H3: nothing on a device is ever deleted ─────────────────────────────

#[test]
fn a_leftover_is_named_and_not_deleted() {
    for cancelled in [false, true] {
        let (mock, storage, portable, folder) = setup();
        let source = tempfile::tempdir().unwrap();
        let file = source.path().join("big.bin");
        std::fs::write(&file, vec![1u8; 100_000]).unwrap();
        let cancel = never();
        {
            let mut s = mock.lock();
            s.keeps_partial = true;
            s.faults.after_bytes = 8_000;
            if cancelled {
                s.faults.cancel = Some(cancel.clone());
            } else {
                s.faults.fail = Some(PortError::Full);
            }
        }
        let outcome = push(&portable, &[&file], &folder, ConflictPolicy::Ask, &cancel);
        assert_eq!(outcome.cancelled, cancelled);
        assert!(
            outcome
                .failures
                .iter()
                .any(|f| f.message.contains("big.bin")),
            "{:?}",
            outcome.failures
        );
        assert_eq!(names_in(&mock.lock(), &storage), ["big.bin"]);
        // The note survives a cancelled job.
        let notes = std::cell::RefCell::new(Vec::new());
        let end = commands::finish(outcome, &|p| notes.borrow_mut().extend(p.failures));
        assert_eq!(end.unwrap_err().code == ErrorCode::Cancelled, cancelled);
        assert!(!notes.borrow().is_empty());
    }
}

/// The file a user already had, which the listing before the copy could not read.
#[test]
fn a_file_that_was_already_there_survives_a_failed_copy() {
    let (mock, storage, portable, folder) = setup();
    let old = mock.lock().add(&storage, "photo.jpg", Some(b"old"));
    mock.lock().unreadable.push(old.clone());
    mock.lock().recovers = true;
    let source = tempfile::tempdir().unwrap();
    let file = source.path().join("photo.jpg");
    std::fs::write(&file, b"new content").unwrap();
    let outcome = push(&portable, &[&file], &folder, ConflictPolicy::Ask, &never());
    assert_eq!(outcome.copied_files, 0);
    assert_eq!(outcome.failures.len(), 1);
    assert_eq!(
        mock.lock().find(&storage, "photo.jpg").unwrap().data,
        b"old"
    );
    assert!(!include_str!("mod.rs").contains("fn delete"));
    assert!(!include_str!("wpd.rs").contains(".Delete("));
}

// ── H2: incomplete listings ─────────────────────────────────────────────

#[test]
fn an_incomplete_listing_is_never_a_complete_copy_or_a_target() {
    for case in 0..2 {
        let (mock, storage, portable, folder) = setup();
        let album = mock.lock().add(&storage, "album", None);
        mock.lock().add(&album, "a.txt", Some(b"a"));
        let b = mock.lock().add(&album, "b.txt", Some(b"b"));
        match case {
            0 => mock.lock().unreadable.push(b),
            _ => mock.lock().cut_at = Some(1),
        }
        let inside = location::join(&folder, "album");
        let listing = list_entries(&portable, &inside, &never()).unwrap();
        assert_eq!(listing.entries.len(), 1);
        assert_eq!(
            (listing.skipped, listing.truncated),
            [(1, false), (0, true)][case]
        );

        let target = tempfile::tempdir().unwrap();
        // The folder itself, all of its rows (select all), and one chosen row.
        for (ids, whole, failures) in [
            (vec![id_of(&portable, &folder, "album")], false, 1),
            (vec![id_of(&portable, &inside, "a.txt")], true, 1),
            (vec![id_of(&portable, &inside, "a.txt")], false, 0),
        ] {
            let outcome = transfer::copy_from_device(
                &portable,
                &ids,
                whole,
                target.path(),
                ConflictPolicy::Skip,
                &never(),
                &|_| {},
            );
            assert_eq!(outcome.failures.len(), failures, "case {case} {whole}");
            assert_eq!(commands::finish(outcome, &|_| {}).is_err(), failures > 0);
        }

        let source = tempfile::tempdir().unwrap();
        let file = source.path().join("c.txt");
        std::fs::write(&file, b"c").unwrap();
        let outcome = push(&portable, &[&file], &inside, ConflictPolicy::Ask, &never());
        assert_eq!(outcome.copied_files, 0, "case {case}");
        assert!(outcome.failures[0].message.contains("Nothing was written"));
        assert!(mock.lock().find(&album, "c.txt").is_none());
    }
}

#[test]
fn a_busy_device_is_asked_again() {
    let (mock, _, portable, folder) = setup();
    list(&portable, &folder);
    mock.lock().busy = 2;
    assert!(list_entries(&portable, &folder, &never()).is_ok());
    mock.lock().busy = 100;
    assert!(list_entries(&portable, &folder, &never()).is_err());
}

// ── M1, M2: what is a disconnect, what is a cancel ──────────────────────

#[test]
fn hresults_are_read_narrowly() {
    let read = |code: u32| map_hresult(0x8007_0000 | code);
    for code in [1167, 433, 1617] {
        assert_eq!(read(code), PortError::Disconnected, "{code}");
    }
    for code in [21, 31] {
        assert!(matches!(read(code), PortError::Unavailable(_)), "{code}");
    }
    for code in [995, 1223] {
        assert!(matches!(read(code), PortError::Aborted(_)), "{code}");
    }
}

#[test]
fn one_failing_object_fails_alone_while_the_device_stays() {
    for code in [21, 31, 995, 1223] {
        let (mock, storage, portable, folder) = setup();
        mock.lock().add(&storage, "a.txt", Some(b"a"));
        mock.lock().add(&storage, "b.txt", Some(b"b"));
        mock.lock().broken.push(("a.txt".to_string(), code));
        let ids = [
            id_of(&portable, &folder, "a.txt"),
            id_of(&portable, &folder, "b.txt"),
        ];
        let target = tempfile::tempdir().unwrap();
        let outcome = pull(
            &portable,
            &ids,
            target.path(),
            ConflictPolicy::Ask,
            &never(),
        );
        assert!(!outcome.cancelled, "{code}");
        assert_eq!(outcome.failures.len(), 1, "{code}");
        assert_ne!(outcome.failures[0].message, DISCONNECTED);
        assert_eq!(files(target.path()), [("b.txt".to_string(), b"b".to_vec())]);

        // The same towards the device.
        let source = tempfile::tempdir().unwrap();
        std::fs::write(source.path().join("c.txt"), b"c").unwrap();
        std::fs::write(source.path().join("d.txt"), b"d").unwrap();
        mock.lock().broken.push(("c.txt".to_string(), code));
        let (c, d) = (source.path().join("c.txt"), source.path().join("d.txt"));
        let outcome = push(&portable, &[&c, &d], &folder, ConflictPolicy::Ask, &never());
        assert!(!outcome.cancelled, "{code}");
        assert_eq!(
            (outcome.copied_files, outcome.failures.len()),
            (1, 1),
            "{code}"
        );

        // Gone from the device list: now it is a disconnect.
        mock.lock().plugged = false;
        assert_eq!(
            portable.explain(&list_token(&folder), map_hresult(0x8007_0000 | code)),
            PortError::Disconnected
        );
    }
}

fn list_token(folder: &str) -> String {
    location::parse(folder).unwrap().device
}

// ── M4: object ids do not survive a reconnect ───────────────────────────

#[test]
fn reused_object_ids_are_never_used() {
    for removal_event in [false, true] {
        let (mock, storage, portable, folder) = setup();
        mock.lock().add(&storage, "keep.txt", Some(b"keep"));
        mock.lock().add(&storage, "other.txt", Some(b"other"));
        let ids = [id_of(&portable, &folder, "keep.txt")];
        mock.lock().reuse_ids();
        if removal_event {
            portable.forget(Some(&PHONE.to_uppercase()));
        } else {
            mock.lock().generation += 1;
        }
        assert!(portable.node(&ids[0]).is_none(), "event {removal_event}");
        let target = tempfile::tempdir().unwrap();
        let outcome = pull(
            &portable,
            &ids,
            target.path(),
            ConflictPolicy::Ask,
            &never(),
        );
        assert_eq!(outcome.failures.len(), 1);
        assert!(files(target.path()).is_empty());
        // Listing again gives the right object under a new id.
        let fresh = [id_of(&portable, &folder, "keep.txt")];
        assert_ne!(fresh, ids);
        pull(
            &portable,
            &fresh,
            target.path(),
            ConflictPolicy::Ask,
            &never(),
        );
        assert_eq!(files(target.path())[0].1, b"keep");
    }
}

#[test]
fn a_reset_during_a_copy_stops_it() {
    let (mock, storage, portable, folder) = setup();
    for name in ["a.txt", "b.txt"] {
        mock.lock().add(&storage, name, Some(b"0123456789"));
    }
    let ids = [
        id_of(&portable, &folder, "a.txt"),
        id_of(&portable, &folder, "b.txt"),
    ];
    {
        let mut s = mock.lock();
        s.faults.after_bytes = 4;
        s.faults.reset = true;
    }
    let target = tempfile::tempdir().unwrap();
    let outcome = pull(
        &portable,
        &ids,
        target.path(),
        ConflictPolicy::Ask,
        &never(),
    );
    assert_eq!(outcome.failures.len(), 1);
    assert_eq!(outcome.failures[0].message, RESET);
    assert_eq!(files(target.path()).len(), 1);

    // Towards the device: the second file is not created under the old folder id.
    let folder_ids = transfer::device_target(&portable, &folder, &never()).unwrap();
    let source = tempfile::tempdir().unwrap();
    let (c, d) = (source.path().join("c.txt"), source.path().join("d.txt"));
    std::fs::write(&c, b"0123456789").unwrap();
    std::fs::write(&d, b"0123456789").unwrap();
    {
        let mut s = mock.lock();
        s.moved = 0;
        s.faults.reset = true;
    }
    let outcome = push(&portable, &[&c, &d], &folder, ConflictPolicy::Ask, &never());
    assert_eq!(outcome.copied_files, 1);
    assert!(outcome.failures.iter().any(|f| f.message == RESET));
    assert!(mock.lock().find(&storage, "d.txt").is_none());
    assert_eq!(
        portable.check(&list_token(&folder), folder_ids.generation),
        Err(PortError::Reset)
    );
}

// ── N1: folders of the same name ────────────────────────────────────────

#[test]
fn incomplete_folders_are_reported_by_their_full_path() {
    let (mock, storage, portable, folder) = setup();
    for parent in ["p", "q"] {
        let p = mock.lock().add(&storage, parent, None);
        let x = mock.lock().add(&p, "x", None);
        let lost = mock.lock().add(&x, "lost.txt", Some(b"1"));
        mock.lock().unreadable.push(lost);
    }
    let ids = [
        id_of(&portable, &folder, "p"),
        id_of(&portable, &folder, "q"),
    ];
    let walked = transfer::walk(&portable, &ids, false, &never()).unwrap();
    let paths: Vec<&str> = walked.failures.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, [format!(r"{folder}\p\x"), format!(r"{folder}\q\x")]);
}

// ── N2b: an object that vanished is not a gap ───────────────────────────

#[test]
fn a_vanished_object_does_not_make_a_folder_incomplete() {
    assert_eq!(map_hresult(0x8004_2009), PortError::NotFound);
    let (mock, storage, portable, folder) = setup();
    mock.lock().add(&storage, "a.txt", Some(b"a"));
    let gone = mock.lock().add(&storage, "gone.txt", Some(b"g"));
    mock.lock().vanished.push(gone);
    let listing = list_entries(&portable, &folder, &never()).unwrap();
    assert_eq!((listing.entries.len(), listing.skipped), (1, 0));
    let source = tempfile::tempdir().unwrap();
    let file = source.path().join("new.txt");
    std::fs::write(&file, b"n").unwrap();
    let outcome = push(&portable, &[&file], &folder, ConflictPolicy::Ask, &never());
    assert_eq!(outcome.copied_files, 1, "{:?}", outcome.failures);
}

// ── N3, N4: the device thread is never held up ──────────────────────────

#[test]
fn busy_is_never_slept_out_on_the_device_thread() {
    assert!(!include_str!("wpd.rs").contains("retry_busy"));
}

#[test]
fn looking_for_leftovers_is_bounded_and_a_full_device_stops_the_job() {
    for full in [false, true] {
        let (mock, _, portable, folder) = setup();
        let source = tempfile::tempdir().unwrap();
        let sources: Vec<_> = ["a", "b", "c"]
            .iter()
            .map(|n| {
                let path = source.path().join(n);
                std::fs::write(&path, vec![1u8; 10_000]).unwrap();
                path
            })
            .collect();
        {
            let mut s = mock.lock();
            s.faults.after_bytes = 1;
            s.faults.fail = Some(if full {
                PortError::Full
            } else {
                PortError::Other("refused".to_string())
            });
            s.slow_after_fault = Some(Duration::from_secs(30));
        }
        let sources: Vec<&Path> = sources.iter().map(|p| p.as_path()).collect();
        let started = Instant::now();
        // The listings of the job itself are not slowed: they happen before the first fault.
        let outcome = push(&portable, &sources, &folder, ConflictPolicy::Ask, &never());
        assert!(started.elapsed() < Duration::from_secs(10));
        assert_eq!(outcome.copied_files, 0);
        let notes = outcome
            .failures
            .iter()
            .filter(|f| f.message.contains("could not be checked"))
            .count();
        if full {
            assert_eq!(outcome.failures[0].message, FULL);
            assert_eq!(notes, 1, "only the first file was tried");
        } else {
            assert_eq!(notes, 3);
        }
    }
}

#[test]
fn a_path_that_is_too_long_is_refused_before_the_download() {
    let (mock, storage, portable, folder) = setup();
    let name = format!("{}.bin", "n".repeat(190));
    mock.lock().add(&storage, &name, Some(b"data"));
    let base = tempfile::tempdir().unwrap();
    let deep = base.path().join("d".repeat(60));
    std::fs::create_dir(&deep).unwrap();
    let ids = [id_of(&portable, &folder, &name)];
    let outcome = pull(&portable, &ids, &deep, ConflictPolicy::Ask, &never());
    assert!(outcome.failures[0].message.contains("too long"));
    assert_eq!(mock.lock().moved, 0);
}

#[test]
fn the_device_root_takes_no_files_and_sources_pass_the_read_gate() {
    let (_, _, portable, folder) = setup();
    let source = source_tree();
    let root = location::root_of(&portable.devices().unwrap()[0].id);
    let outcome = push(
        &portable,
        &[source.path()],
        &root,
        ConflictPolicy::Ask,
        &never(),
    );
    assert_eq!(outcome.failures.len(), 1);
    for bad in [
        folder.as_str(),
        r"\\.\PhysicalDrive0",
        r"C:\x:ads",
        r"C:\x\NUL",
        "rel",
    ] {
        assert!(disk_sources(&[bad.to_string()]).is_err(), "{bad}");
    }
}

// ── Open ────────────────────────────────────────────────────────────────

#[test]
fn an_opened_file_is_a_marked_copy_in_the_temp_folder() {
    let (mock, storage, portable, folder) = setup();
    mock.lock().add(&storage, "setup.exe. ", Some(b"MZ"));
    mock.lock().add(&storage, "x\u{202E}gpj.exe", Some(b"MZ"));
    let big = mock.lock().add(&storage, "huge.mp4", Some(b""));
    mock.lock().object(&big).size = Some(crate::archive_open::MAX_OPEN_BYTES + 1);
    let base = tempfile::tempdir().unwrap();
    let temp = crate::archive_open::OpenTemp::new(base.path().join("open-temp"));
    let fetch = |name: &str| {
        let id = id_of(&portable, &folder, name);
        transfer::fetch_for_open(&portable, &id, &temp, &never())
    };
    let file = fetch("setup.exe").unwrap();
    assert!(file.starts_with(temp.session_dir()));
    assert_eq!(std::fs::read(&file).unwrap(), b"MZ");
    // The sanitised name is what the confirmation judges.
    assert!(crate::shell_open::is_risky_target(&file).unwrap());
    #[cfg(windows)]
    {
        let zone = std::fs::read_to_string(format!("{}:Zone.Identifier", file.display())).unwrap();
        assert!(zone.contains("ZoneId=3"));
    }
    assert_ne!(
        fetch("setup.exe").unwrap(),
        file,
        "edits of an earlier copy are kept"
    );
    assert!(fetch("x_gpj.exe").is_err());
    assert!(fetch("huge.mp4").is_err());
}

// ── Fail closed ─────────────────────────────────────────────────────────

#[test]
fn filesystem_gates_refuse_device_locations() {
    let path = r"mtp:\\d0123456789ab\Internal storage\a.txt";
    for spelling in [
        path.to_string(),
        path.to_uppercase(),
        format!("  {path}"),
        "mtp:x".into(),
    ] {
        assert!(
            crate::domain::validate_path(&spelling).is_err(),
            "{spelling}"
        );
        assert!(crate::path_guard::check_str(&spelling).is_err());
        assert!(crate::path_guard::check_local_str(&spelling).is_err());
        assert!(crate::ipc::check_write_target(&spelling).is_err());
        assert!(crate::ipc::prepare_read_source(&spelling).is_err());
    }
}

#[test]
fn every_other_command_refuses_a_device_location() {
    let source = include_str!("../lib.rs");
    let start = source
        .find("portable::guard(tauri::generate_handler![")
        .unwrap();
    let block = &source[start..start + source[start..].find("]))").unwrap()];
    let commands: Vec<&str> = block
        .lines()
        .skip(1)
        .map(|l| l.trim().trim_end_matches(','))
        .filter(|l| !l.is_empty() && !l.starts_with("//"))
        .map(|l| l.rsplit("::").next().unwrap())
        .collect();
    assert!(commands.len() > 100, "{}", commands.len());
    let path = r"mtp:\\d0123456789ab\Internal storage";
    for args in [
        serde_json::json!({ "path": path }),
        serde_json::json!({ "paths": [r"C:\a", path] }),
        serde_json::json!({ "request": { "destinationPath": path } }),
    ] {
        for command in &commands {
            let exempt = command.starts_with("portable_") || *command == "save_prefs";
            assert_eq!(refuses(command, &args), !exempt, "{command}");
        }
    }
    assert!(!refuses(
        "list_dir",
        &serde_json::json!({ "path": r"C:\mtp:" })
    ));
    assert!(!refuses(
        "ai_ask",
        &serde_json::json!({ "text": "mtp: what is it?" })
    ));
}

// ── Worker thread ───────────────────────────────────────────────────────

fn worker(abandoned: &Arc<AtomicUsize>) -> Worker<u32> {
    Worker::spawn("test-device", abandoned.clone(), || 0).unwrap()
}

#[test]
fn waiting_behind_a_healthy_job_is_not_a_timeout() {
    let abandoned = Arc::new(AtomicUsize::new(0));
    let device = Arc::new(worker(&abandoned));
    let running = device.clone();
    // Silent for 800 ms, which its own limit of 5 s allows.
    let long = std::thread::spawn(move || {
        running.call(Duration::from_secs(5), &never(), |_, _| {
            std::thread::sleep(Duration::from_millis(800));
            Ok(())
        })
    });
    std::thread::sleep(Duration::from_millis(50));
    // Queued behind it with a far shorter idle limit of its own.
    let queued = device.call(Duration::from_millis(200), &never(), |_, _| Ok(()));
    assert_eq!(queued, Ok(()));
    assert_eq!(long.join().unwrap(), Ok(()));
    assert!(!device.is_dead());
}

#[test]
fn a_step_may_be_allowed_a_longer_silence() {
    let abandoned = Arc::new(AtomicUsize::new(0));
    let slow = worker(&abandoned).call(Duration::from_millis(200), &never(), |_, beat| {
        beat.allow(Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(600));
        beat.tick();
        Ok(())
    });
    assert_eq!(slow, Ok(()));
}

#[test]
fn an_abandoned_thread_is_counted_until_it_ends() {
    let abandoned = Arc::new(AtomicUsize::new(0));
    let device = worker(&abandoned);
    let out = device.call(Duration::from_millis(100), &never(), |_, _| {
        std::thread::sleep(Duration::from_millis(600));
        Ok(())
    });
    assert_eq!(out, Err(PortError::Timeout));
    assert_eq!(abandoned.load(Ordering::SeqCst), 1);
    drop(device);
    let started = Instant::now();
    while abandoned.load(Ordering::SeqCst) != 0 {
        assert!(started.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_hung_call_times_out_and_cancel_returns_at_once() {
    let abandoned = Arc::new(AtomicUsize::new(0));
    let worker = worker(&abandoned);
    let ok = worker.call(Duration::from_secs(5), &never(), |n, _| {
        *n += 1;
        Ok(*n)
    });
    assert_eq!(ok, Ok(1));
    // Progress keeps a slow call alive.
    let slow = worker.call(Duration::from_millis(300), &never(), |_, beat| {
        for _ in 0..10 {
            std::thread::sleep(Duration::from_millis(60));
            beat.tick();
        }
        Ok(())
    });
    assert_eq!(slow, Ok(()));

    let cancel = never();
    let canceller = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        canceller.cancel();
    });
    let hang = |_: &mut u32, _: &worker::Beat| {
        std::thread::sleep(Duration::from_secs(600));
        Ok(())
    };
    let started = Instant::now();
    assert_eq!(
        worker.call(Duration::from_secs(2), &cancel, hang),
        Err(PortError::Cancelled)
    );
    // Queued behind the stuck job, which may be silent for its own limit and no longer.
    assert_eq!(
        worker.call(Duration::from_millis(200), &never(), |_, _| Ok(())),
        Err(PortError::Timeout)
    );
    assert!(worker.is_dead());
    assert!(started.elapsed() < Duration::from_secs(20));
    // Dropping the worker does not wait for the stuck thread.
    drop(worker);
}

/// Manual smoke of the real enumeration (lists devices, opens none):
/// `cargo test -p ferrum --lib real_enumeration -- --ignored --nocapture`
#[cfg(windows)]
#[test]
#[ignore = "talks to the real Windows Portable Devices service"]
fn real_enumeration_returns() {
    let started = Instant::now();
    let found = super::wpd::WpdBackend::default().devices();
    println!(
        "devices: {:?} in {:?}",
        found.map(|d| d.len()),
        started.elapsed()
    );
}

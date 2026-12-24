//! FER-606: the threaded ZIP writer must produce the sequential archive, and fail like it.

use super::super::{
    SOURCE_UNREADABLE, create_zip_progress_threaded, create_zip_via_progress_with_level,
    needs_zip64, test_zip,
};
use super::{Config, Opener, open_file};
use crate::archive_contract::{
    ArchiveCompressionLevel, ArchiveConflictPolicy, ArchiveError, ArchiveErrorCode, ArchiveLimits,
    ArchiveProgress, ArchiveTestStatus,
};
use std::fs;
use std::io::{BufWriter, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

struct Dir(PathBuf);

impl Dir {
    fn new(tag: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ferrum-zipmt-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src")).unwrap();
        fs::create_dir_all(root.join("out")).unwrap();
        Self(root)
    }

    fn source(&self) -> PathBuf {
        self.0.join("src")
    }

    fn out(&self, name: &str) -> PathBuf {
        self.0.join("out").join(name)
    }

    fn leftovers(&self) -> Vec<String> {
        fs::read_dir(self.0.join("out"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn noise(len: usize, mut s: u64) -> Vec<u8> {
    (0..len)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            s as u8
        })
        .collect()
}

/// Small text and random files, an empty file, empty folders, Unicode names, and two files above
/// the test's small-file limit in the middle of the order.
fn tree(dir: &Dir) {
    let src = dir.source();
    for d in ["a", "b/deep", "empty", "b/also empty", "Ünï 日本"] {
        fs::create_dir_all(src.join(d)).unwrap();
    }
    for i in 0..120u64 {
        let len = (i as usize * 977) % 20_000;
        let data = if i % 2 == 0 {
            format!("line {i} of compressible text\n")
                .repeat(len / 30 + 1)
                .into_bytes()
        } else {
            noise(len, i + 1)
        };
        let folder = ["a", "b/deep", "Ünï 日本"][i as usize % 3];
        fs::write(src.join(folder).join(format!("f{i:03}.dat")), data).unwrap();
    }
    fs::write(src.join("a/empty.txt"), b"").unwrap();
    fs::write(src.join("Ünï 日本/résumé 📄.txt"), b"unicode name").unwrap();
    fs::write(src.join("a/f050-big.bin"), noise(300_000, 7)).unwrap();
    fs::write(src.join("b/big.txt"), "big text\n".repeat(60_000)).unwrap();
}

fn limits() -> ArchiveLimits {
    ArchiveLimits {
        max_entries: 10_000,
        max_total_bytes: u64::MAX,
        max_entry_bytes: u64::MAX,
        max_depth: 32,
    }
}

fn config(threads: usize, open: Opener<'_>) -> Config<'_> {
    Config {
        threads,
        small_limit: 100_000,
        memory_budget: super::MEMORY_BUDGET,
        offset_limit: super::OFFSET_LIMIT,
        open,
    }
}

fn pack(
    dir: &Dir,
    name: &str,
    level: ArchiveCompressionLevel,
    workers: Config<'_>,
    progress: &mut dyn FnMut(ArchiveProgress) -> bool,
) -> Result<PathBuf, ArchiveError> {
    create_zip_via_progress_with_level(
        &[dir.source().to_string_lossy().into_owned()],
        &dir.out(name),
        &limits(),
        ArchiveConflictPolicy::Overwrite,
        level,
        &|file| Box::new(BufWriter::new(file)),
        workers,
        progress,
    )
}

fn bytes(dir: &Dir, name: &str, workers: Config<'_>) -> Vec<u8> {
    let path = pack(
        dir,
        name,
        ArchiveCompressionLevel::Normal,
        workers,
        &mut |_| true,
    )
    .unwrap();
    fs::read(path).unwrap()
}

fn assert_intact(path: &Path) {
    let report = test_zip(path, None).unwrap();
    assert!(
        report
            .entries
            .iter()
            .all(|e| e.status == ArchiveTestStatus::Passed),
        "{report:?}"
    );
}

#[test]
fn every_level_and_thread_count_writes_the_sequential_archive() {
    let dir = Dir::new("same");
    tree(&dir);
    for level in [
        ArchiveCompressionLevel::Store,
        ArchiveCompressionLevel::Fast,
        ArchiveCompressionLevel::Normal,
        ArchiveCompressionLevel::Max,
    ] {
        let mut sequential = Vec::new();
        for threads in [1, 2, 4, 4, 8] {
            let mut seen = (0u64, 0u64);
            let mut total = None;
            let path = pack(
                &dir,
                "x.zip",
                level,
                config(threads, &open_file),
                &mut |p| {
                    assert!(p.processed_bytes >= seen.0 && p.processed_entries >= seen.1);
                    seen = (p.processed_bytes, p.processed_entries);
                    total = p.total_bytes.zip(p.total_entries);
                    true
                },
            )
            .unwrap();
            assert_eq!(Some(seen), total, "progress ends at the totals");
            let written = fs::read(&path).unwrap();
            if threads == 1 {
                assert_intact(&path);
                sequential = written;
            } else {
                assert!(
                    written == sequential,
                    "{level:?} with {threads} threads differs"
                );
            }
        }
    }
}

#[test]
fn entries_past_the_offset_limit_are_streamed_and_identical() {
    let dir = Dir::new("offset");
    tree(&dir);
    let expected = bytes(&dir, "seq.zip", config(1, &open_file));
    let mut limited = config(4, &open_file);
    limited.offset_limit = 50_000;
    assert!(bytes(&dir, "mt.zip", limited) == expected);
}

#[test]
fn data_in_flight_stays_within_the_budget() {
    let dir = Dir::new("budget");
    tree(&dir);
    let files = super::super::collect_sources(
        &[dir.source().to_string_lossy().into_owned()],
        &dir.out("x.zip"),
        ArchiveConflictPolicy::Overwrite,
        &limits(),
    )
    .unwrap();
    let expected = bytes(&dir, "seq.zip", config(1, &open_file));
    // Smaller than some files (which are then streamed) and than a full queue.
    for budget in [3_000, 15_000, 120_000] {
        let mut workers = config(8, &open_file);
        workers.memory_budget = budget;
        let out = fs::File::create(dir.out("mt.zip")).unwrap();
        let peak = super::super::write_zip(
            BufWriter::new(out),
            &files,
            ArchiveCompressionLevel::Normal,
            workers,
            &mut |_| true,
        )
        .unwrap();
        assert!(peak > 0 && peak <= budget, "peak {peak} of {budget}");
        assert!(fs::read(dir.out("mt.zip")).unwrap() == expected);
    }
}

#[test]
fn incompressible_data_never_outgrows_its_reservation() {
    let dir = Dir::new("bound");
    for len in [0usize, 1, 100, 65_535, 65_536, 90_000] {
        let file = dir.source().join(format!("{len}.bin"));
        fs::write(&file, noise(len, len as u64 + 1)).unwrap();
        for level in [
            ArchiveCompressionLevel::Fast,
            ArchiveCompressionLevel::Normal,
            ArchiveCompressionLevel::Max,
        ] {
            let zip = dir.out("x.zip");
            create_zip_progress_threaded(
                &[file.to_string_lossy().into_owned()],
                &zip,
                &limits(),
                ArchiveConflictPolicy::Overwrite,
                level,
                1,
                &mut |_| true,
            )
            .unwrap();
            let size = fs::metadata(&zip).unwrap().len();
            // The one-entry archive is exactly what a worker buffers.
            let name_len = file.file_name().unwrap().len();
            let reserved = super::cost(len as u64, name_len);
            assert!(size <= reserved, "{len} {level:?}: {size} > {reserved}");
        }
    }
}

#[test]
fn cancel_in_the_middle_leaves_nothing() {
    let dir = Dir::new("cancel");
    tree(&dir);
    let error = pack(
        &dir,
        "x.zip",
        ArchiveCompressionLevel::Normal,
        config(4, &open_file),
        &mut |p| p.processed_entries < 40,
    )
    .unwrap_err();
    assert_eq!(error.code, ArchiveErrorCode::Cancelled);
    assert!(dir.leftovers().is_empty(), "{:?}", dir.leftovers());
}

/// Hands out one byte every few milliseconds.
struct Slow(Box<dyn Read>);

impl Read for Slow {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        std::thread::sleep(Duration::from_millis(5));
        let n = buf.len().min(1);
        self.0.read(&mut buf[..n])
    }
}

#[test]
fn cancel_while_waiting_for_a_slow_worker_is_quick() {
    let dir = Dir::new("slow");
    for i in 0..8 {
        fs::write(dir.source().join(format!("{i}.bin")), noise(50_000, i + 1)).unwrap();
    }
    let slow: Opener<'_> = &|path| Ok(Box::new(Slow(open_file(path)?)) as Box<dyn Read>);
    let started = Instant::now();
    let error = pack(
        &dir,
        "x.zip",
        ArchiveCompressionLevel::Normal,
        config(4, slow),
        &mut |_| started.elapsed() < Duration::from_millis(200),
    )
    .unwrap_err();
    assert_eq!(error.code, ArchiveErrorCode::Cancelled);
    // Reading even one of these files to the end would take minutes.
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(dir.leftovers().is_empty());
}

struct FailAfter(Box<dyn Read>, usize);

impl Read for FailAfter {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.1 == 0 {
            return Err(std::io::Error::other("sector unreadable"));
        }
        let n = buf.len().min(self.1);
        let n = self.0.read(&mut buf[..n])?;
        self.1 -= n;
        Ok(n)
    }
}

#[test]
fn a_read_error_in_the_middle_is_the_sequential_error_and_leaves_nothing() {
    let dir = Dir::new("readerr");
    tree(&dir);
    let broken: Opener<'_> = &|path| {
        let inner = open_file(path)?;
        Ok(if path.ends_with("f061.dat") {
            Box::new(FailAfter(inner, 100)) as Box<dyn Read>
        } else {
            inner
        })
    };
    let errors: Vec<ArchiveError> = [1, 4]
        .into_iter()
        .map(|threads| {
            pack(
                &dir,
                "x.zip",
                ArchiveCompressionLevel::Normal,
                config(threads, broken),
                &mut |_| true,
            )
            .unwrap_err()
        })
        .collect();
    assert_eq!(errors[0], errors[1]);
    assert!(errors[1].message.starts_with(SOURCE_UNREADABLE));
    assert!(dir.leftovers().is_empty());
}

#[cfg(windows)]
#[test]
fn a_locked_file_fails_the_archive_and_leaves_nothing() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = Dir::new("locked");
    tree(&dir);
    let _lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(dir.source().join("b/deep/f061.dat"))
        .unwrap();
    let error = create_zip_progress_threaded(
        &[dir.source().to_string_lossy().into_owned()],
        &dir.out("x.zip"),
        &limits(),
        ArchiveConflictPolicy::Overwrite,
        ArchiveCompressionLevel::Normal,
        4,
        &mut |_| true,
    )
    .unwrap_err();
    assert!(error.message.starts_with(SOURCE_UNREADABLE), "{error:?}");
    assert!(dir.leftovers().is_empty());
}

#[test]
fn a_file_that_grows_or_shrinks_while_being_read_matches_sequential() {
    let dir = Dir::new("resize");
    tree(&dir);
    let changing: Opener<'_> = &|path| {
        let inner = open_file(path)?;
        Ok(if path.ends_with("f061.dat") {
            // Grew after it was measured: more than the reservation.
            Box::new(inner.chain(std::io::Cursor::new(noise(200_000, 3)))) as Box<dyn Read>
        } else if path.ends_with("f062.dat") {
            Box::new(inner.take(10)) as Box<dyn Read>
        } else {
            inner
        })
    };
    let expected = bytes(&dir, "seq.zip", config(1, changing));
    let actual = bytes(&dir, "mt.zip", config(4, changing));
    assert!(actual == expected);
    assert_intact(&dir.out("mt.zip"));
}

#[test]
fn a_panic_in_a_worker_is_an_error_not_a_hang() {
    let dir = Dir::new("panic");
    tree(&dir);
    let panics: Opener<'_> = &|path| {
        assert!(!path.ends_with("f061.dat"), "boom");
        open_file(path)
    };
    let error = pack(
        &dir,
        "x.zip",
        ArchiveCompressionLevel::Normal,
        config(2, panics),
        &mut |_| true,
    )
    .unwrap_err();
    assert_eq!(error.code, ArchiveErrorCode::Io);
    assert!(error.message.contains("f061.dat"), "{error:?}");
    assert!(dir.leftovers().is_empty());
}

#[test]
fn only_large_or_unmeasured_files_get_zip64_sizes() {
    assert!(!needs_zip64(Some(0)));
    assert!(!needs_zip64(Some(super::SMALL_LIMIT)));
    assert!(needs_zip64(Some(u32::MAX as u64 - 1)));
    assert!(needs_zip64(Some(u64::MAX)));
    assert!(needs_zip64(None));
}

/// Needs about 4 GiB of free disk in the temp folder for some seconds.
#[test]
#[ignore = "writes a 4 GiB source file; run by hand"]
fn a_file_over_four_gib_is_packed_whole() {
    let dir = Dir::new("over4g");
    let file = dir.source().join("big.bin");
    let len = u32::MAX as u64 + 4096;
    fs::File::create(&file).unwrap().set_len(len).unwrap();
    fs::write(dir.source().join("z-after.txt"), b"after").unwrap();
    let zip = dir.out("big.zip");
    create_zip_progress_threaded(
        &[dir.source().to_string_lossy().into_owned()],
        &zip,
        &ArchiveLimits {
            // As in `archive_jobs::run_create_every`.
            max_entries: 100_000,
            max_total_bytes: u64::MAX,
            max_entry_bytes: 512 * 1024 * 1024,
            max_depth: 32,
        },
        ArchiveConflictPolicy::Overwrite,
        ArchiveCompressionLevel::Fast,
        4,
        &mut |_| true,
    )
    .unwrap();
    let mut archive = zip::ZipArchive::new(fs::File::open(&zip).unwrap()).unwrap();
    let mut big = archive.by_name("src/big.bin").unwrap();
    assert_eq!(big.size(), len);
    // Reading to the end also checks the CRC.
    assert_eq!(std::io::copy(&mut big, &mut std::io::sink()).unwrap(), len);
    drop(big);
    let mut after = String::new();
    archive
        .by_name("src/z-after.txt")
        .unwrap()
        .read_to_string(&mut after)
        .unwrap();
    assert_eq!(after, "after");
}

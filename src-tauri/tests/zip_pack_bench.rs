//! FER-606 evidence harness: ZIP pack wall time on generated data (ignored, not a gate).
//!
//! ```text
//! FER606_DIR=<empty folder> cargo test --release --test zip_pack_bench -- --ignored --nocapture
//! ```
//!
//! Data is generated once into `FER606_DIR` (kept, so other archivers can be timed on the same
//! files); delete the folder afterwards. Timings are warm-file-cache.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use ferrum_lib::archive_contract::{ArchiveCompressionLevel, ArchiveConflictPolicy, ArchiveLimits};
use ferrum_lib::archive_create_test::create_zip_progress_threaded;

fn xorshift(s: &mut u64) -> u64 {
    *s ^= *s << 13;
    *s ^= *s >> 7;
    *s ^= *s << 17;
    *s
}

/// Log-like text: compressible, but not one repeated line.
fn text(len: usize, seed: &mut u64) -> Vec<u8> {
    const WORDS: [&str; 16] = [
        "error", "info", "request", "user", "session", "copied", "file", "folder", "archive",
        "server", "timeout", "retry", "value", "status", "path", "done",
    ];
    let mut out = Vec::with_capacity(len + 128);
    while out.len() < len {
        let r = xorshift(seed);
        write!(
            out,
            "2026-12-24 {:05} [{}]",
            r % 100_000,
            WORDS[(r >> 20) as usize % 16]
        )
        .unwrap();
        for i in 0..6 {
            write!(out, " {}", WORDS[(r >> (24 + i * 4)) as usize % 16]).unwrap();
        }
        writeln!(out, " id={:x}", r >> 40).unwrap();
    }
    out.truncate(len);
    out
}

fn random(len: usize, seed: &mut u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(len + 8);
    while out.len() < len {
        out.extend_from_slice(&xorshift(seed).to_le_bytes());
    }
    out.truncate(len);
    out
}

/// A: 5,000 files in 50 folders, 1-63 KiB (about 160 MB), even files text, odd files random.
fn make_small(root: &Path) {
    let mut seed = 0x6066_6066_u64;
    for i in 0..5000usize {
        let dir = root.join(format!("d{:02}", i % 50));
        fs::create_dir_all(&dir).unwrap();
        let len = 1024 + (xorshift(&mut seed) as usize % (62 * 1024));
        let data = if i % 2 == 0 {
            text(len, &mut seed)
        } else {
            random(len, &mut seed)
        };
        fs::write(dir.join(format!("f{i:04}.dat")), data).unwrap();
    }
}

/// B: one 512 MiB compressible file.
fn make_big(path: &Path) {
    let mut seed = 0xB16_u64;
    let mut out = std::io::BufWriter::new(fs::File::create(path).unwrap());
    for _ in 0..512 {
        out.write_all(&text(1 << 20, &mut seed)).unwrap();
    }
    out.flush().unwrap();
}

fn pack(source: &Path, dest: &Path, level: ArchiveCompressionLevel, threads: usize) -> (f64, u64) {
    let limits = ArchiveLimits {
        max_entries: 100_000,
        max_total_bytes: u64::MAX,
        max_entry_bytes: u64::MAX,
        max_depth: 32,
    };
    let started = Instant::now();
    create_zip_progress_threaded(
        &[source.to_string_lossy().into_owned()],
        dest,
        &limits,
        ArchiveConflictPolicy::Overwrite,
        level,
        threads,
        &mut |_| true,
    )
    .unwrap();
    let secs = started.elapsed().as_secs_f64();
    let size = fs::metadata(dest).unwrap().len();
    fs::remove_file(dest).unwrap();
    (secs, size)
}

fn report(label: &str, mut run: impl FnMut() -> (f64, u64), runs: usize) {
    let mut times = Vec::new();
    let mut size = 0;
    for _ in 0..runs {
        let (t, s) = run();
        times.push(t);
        size = s;
    }
    let all: Vec<String> = times.iter().map(|t| format!("{t:.2}")).collect();
    times.sort_by(f64::total_cmp);
    println!(
        "{label:<28} median {:>7.2} s  runs [{}]  zip {size} bytes",
        times[times.len() / 2],
        all.join(", ")
    );
}

#[test]
#[ignore = "benchmark; needs FER606_DIR"]
fn zip_pack_bench() {
    let root = PathBuf::from(std::env::var("FER606_DIR").expect("set FER606_DIR"));
    let small = root.join("setA");
    let big = root.join("setB.log");
    if !small.exists() {
        make_small(&small);
    }
    if !big.exists() {
        make_big(&big);
    }
    let zip = root.join("ferrum.zip");
    use ArchiveCompressionLevel::{Normal, Store};
    pack(&small, &zip, Store, 1); // warm the file cache
    report("A store (no deflate)", || pack(&small, &zip, Store, 1), 3);
    for threads in [1, 2, 4, 8, 16] {
        let label = format!("A normal, {threads} thread(s)");
        report(&label, || pack(&small, &zip, Normal, threads), 3);
    }
    report("B store (no deflate)", || pack(&big, &zip, Store, 1), 3);
    for threads in [1, 8] {
        let label = format!("B normal, {threads} thread(s)");
        report(&label, || pack(&big, &zip, Normal, threads), 3);
    }
}

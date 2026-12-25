//! Hostile ZIP headers: regressions for GHSA-m665-v7pm-7grj (local and central headers
//! disagree), GHSA-q7v9-x93c-xqv3 (symlink with a huge declared size) and GHSA-8hxf-qr8p-62x4
//! (AES entry that ends early, so its authentication code is never checked).
//!
//! Every case goes through Ferrum's own provider and checks that the archive is refused or that
//! only the central-directory view is used, with nothing written outside the destination.

#[path = "../src/archive_contract.rs"]
#[allow(dead_code)]
mod archive_contract;
#[allow(clippy::duplicate_mod, dead_code)]
#[path = "../src/archive_create_test.rs"]
mod archive_create_test;
#[allow(clippy::duplicate_mod, dead_code)]
#[path = "../src/archive_extract.rs"]
mod archive_extract;
#[path = "../src/archive_zip.rs"]
#[allow(dead_code)]
mod archive_zip;
#[path = "../src/archive_publish.rs"]
pub mod publish;

use archive_contract::{
    ArchiveConflictPolicy, ArchiveError, ArchiveErrorCode as Code, ArchiveExtractRequest,
    ArchiveLimits, ArchiveListRequest, ArchiveProvider, ArchiveReadRequest, ArchiveTestStatus,
    Location, MemberPath,
};
use archive_zip::ZipProvider;
use std::fs;
use std::io::{Cursor, Write as _};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use zip::write::SimpleFileOptions;
use zip::{AesMode, CompressionMethod, ZipWriter};

const PASSWORD: &str = "correct horse battery staple";

static SEQ: AtomicU64 = AtomicU64::new(0);

/// `<root>/case.zip` and the empty `<root>/dest`; removed on drop.
struct Case {
    root: PathBuf,
    archive: PathBuf,
    dest: PathBuf,
}

impl Case {
    fn new(bytes: &[u8]) -> Self {
        let root = std::env::temp_dir().join(format!(
            "ferrum-zipdiff-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&root);
        let dest = root.join("dest");
        fs::create_dir_all(&dest).unwrap();
        let archive = root.join("case.zip");
        fs::write(&archive, bytes).unwrap();
        Self {
            root,
            archive,
            dest,
        }
    }

    fn extract_with(
        &self,
        password: Option<&str>,
        max_total_bytes: u64,
    ) -> Result<(), ArchiveError> {
        ZipProvider::new().extract(
            &ArchiveExtractRequest {
                archive_path: self.archive.to_string_lossy().into_owned(),
                member_paths: Vec::new(),
                base_member_path: None,
                destination_path: self.dest.to_string_lossy().into_owned(),
                conflict: ArchiveConflictPolicy::Overwrite,
                limits: ArchiveLimits {
                    max_entries: 100,
                    max_total_bytes,
                    max_entry_bytes: 1024 * 1024,
                    max_depth: 8,
                },
                password: password.map(str::to_owned),
            },
            &mut |_| true,
        )
    }

    fn extract(&self) -> Result<(), ArchiveError> {
        self.extract_with(None, 1024 * 1024)
    }

    fn listed(&self) -> Result<Vec<String>, ArchiveError> {
        let response = ZipProvider::new().list(&ArchiveListRequest {
            location: Location::Archive {
                archive_path: self.archive.to_string_lossy().into_owned(),
                member_path: MemberPath::parse("").unwrap(),
            },
            request_token: 1,
            password: None,
        })?;
        Ok(response.entries.into_iter().map(|e| e.name).collect())
    }

    fn read(&self, member: &str, password: Option<&str>) -> Result<Vec<u8>, ArchiveError> {
        let mut out = Vec::new();
        ZipProvider::new().read(
            &ArchiveReadRequest {
                location: Location::Archive {
                    archive_path: self.archive.to_string_lossy().into_owned(),
                    member_path: MemberPath::parse(member).unwrap(),
                },
                max_bytes: 1024 * 1024,
                password: password.map(str::to_owned),
            },
            &mut |bytes| {
                out.extend_from_slice(bytes);
                Ok(())
            },
        )?;
        Ok(out)
    }

    /// True when Test Archive reports the whole archive as good.
    fn test_passes(&self, password: Option<&str>) -> bool {
        archive_create_test::test_zip(&self.archive, password).is_ok_and(|report| {
            report
                .entries
                .iter()
                .all(|e| matches!(e.status, ArchiveTestStatus::Passed))
        })
    }

    /// Every file and folder below the case root, relative, sorted.
    fn tree(&self) -> Vec<String> {
        fn walk(dir: &std::path::Path, base: &std::path::Path, out: &mut Vec<String>) {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                out.push(
                    path.strip_prefix(base)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
                if path.is_dir() {
                    walk(&path, base, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.root, &self.root, &mut out);
        out.sort();
        out
    }

    fn assert_nothing_extracted(&self) {
        assert_eq!(self.tree(), ["case.zip", "dest"]);
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn stored() -> SimpleFileOptions {
    SimpleFileOptions::default().compression_method(CompressionMethod::Stored)
}

fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in entries {
        w.start_file(*name, stored()).unwrap();
        w.write_all(content).unwrap();
    }
    w.finish().unwrap().into_inner()
}

/// Offsets of every record starting with `signature`.
fn records(bytes: &[u8], signature: &[u8; 4]) -> Vec<usize> {
    (0..bytes.len().saturating_sub(3))
        .filter(|&i| &bytes[i..i + 4] == signature)
        .collect()
}

const LOCAL: &[u8; 4] = b"PK\x03\x04";
const CENTRAL: &[u8; 4] = b"PK\x01\x02";

fn put_u32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

// ---------------------------------------------- GHSA-m665-v7pm-7grj ---

/// The local header names a traversal path, the central directory a harmless one. Only the
/// central name may ever be listed or written.
#[test]
fn local_name_that_differs_from_central_is_never_used() {
    let mut bytes = zip_of(&[("report.pdf", b"clean")]);
    let local = records(&bytes, LOCAL)[0];
    bytes[local + 30..local + 40].copy_from_slice(b"../evil.sh");
    let case = Case::new(&bytes);
    assert_eq!(case.listed().unwrap(), ["report.pdf"]);
    assert_eq!(case.read("report.pdf", None).unwrap(), b"clean");
    case.extract().unwrap();
    assert_eq!(case.tree(), ["case.zip", "dest", "dest/report.pdf"]);
}

/// Local sizes, CRC and method that lie are ignored: the central values are used.
#[test]
fn local_size_and_method_that_differ_from_central_do_not_change_the_output() {
    let mut bytes = zip_of(&[("a.txt", b"central view")]);
    let local = records(&bytes, LOCAL)[0];
    bytes[local + 8..local + 10].copy_from_slice(&8u16.to_le_bytes()); // "deflated"
    put_u32(&mut bytes, local + 14, 0xDEAD_BEEF);
    put_u32(&mut bytes, local + 18, 3);
    put_u32(&mut bytes, local + 22, 9999);
    let case = Case::new(&bytes);
    assert_eq!(case.read("a.txt", None).unwrap(), b"central view");
    case.extract().unwrap();
    assert_eq!(fs::read(case.dest.join("a.txt")).unwrap(), b"central view");
}

/// More data than the central directory declares is refused and leaves no file.
#[test]
fn central_size_smaller_than_the_data_is_refused() {
    let mut bytes = zip_of(&[("a.txt", b"twelve bytes")]);
    let central = records(&bytes, CENTRAL)[0];
    put_u32(&mut bytes, central + 24, 3);
    let case = Case::new(&bytes);
    assert!(case.extract().is_err());
    case.assert_nothing_extracted();
    assert!(!case.test_passes(None));
}

/// Two records under one name: at most one file, under that name, inside the destination.
#[test]
fn duplicate_names_write_only_inside_the_destination() {
    let mut bytes = zip_of(&[("a.txt", b"first"), ("b.txt", b"second")]);
    for (signature, name_at) in [(LOCAL, 30), (CENTRAL, 46)] {
        let second = records(&bytes, signature)[1];
        bytes[second + name_at..second + name_at + 5].copy_from_slice(b"a.txt");
    }
    let case = Case::new(&bytes);
    if case.extract().is_ok() {
        assert_eq!(case.tree(), ["case.zip", "dest", "dest/a.txt"]);
    } else {
        case.assert_nothing_extracted();
    }
}

/// Two central records sharing one local record still count twice against the size quota.
#[test]
fn overlapping_entries_count_against_the_quota() {
    let mut w = ZipWriter::new(Cursor::new(Vec::new()));
    w.start_file("a.bin", stored()).unwrap();
    w.write_all(&[7u8; 600]).unwrap();
    w.shallow_copy_file("a.bin", "b.bin").unwrap();
    let case = Case::new(&w.finish().unwrap().into_inner());
    let refused = case.extract_with(None, 1000).unwrap_err();
    assert_eq!(refused.code, Code::LimitExceeded);
    case.assert_nothing_extracted();
}

// ---------------------------------------------- GHSA-q7v9-x93c-xqv3 ---

/// The advisory's 112-byte archive: one symlink entry `a` declaring 2^62 bytes.
const HUGE_SYMLINK: &[u8] = &[
    0x50, 0x4b, 0x03, 0x04, 0x2d, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff,
    0xff, 0xff, 0x01, 0, 0, 0, 0x61, 0x50, 0x4b, 0x01, 0x02, 0x2d, 0x03, 0x2d, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0x01, 0, 0x0c, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0xff, 0xa1, 0, 0, 0, 0, 0x61, 0x01, 0, 0x08, 0, 0, 0, 0, 0, 0, 0, 0, 0x40, 0x50, 0x4b, 0x05,
    0x06, 0, 0, 0, 0, 0x01, 0, 0x01, 0, 0x3b, 0, 0, 0, 0x1f, 0, 0, 0, 0, 0,
];

#[test]
fn symlink_with_huge_declared_size_is_refused_without_allocating_it() {
    let case = Case::new(HUGE_SYMLINK);
    assert!(case.extract().is_err());
    case.assert_nothing_extracted();
    assert!(!case.test_passes(None));
    let _ = case.listed();
    let _ = case.read("a", None);
    case.assert_nothing_extracted();
}

/// A symlink entry is never turned into a link: it is written as a plain file.
#[test]
fn symlink_entry_is_written_as_a_plain_file() {
    let mut w = ZipWriter::new(Cursor::new(Vec::new()));
    w.add_symlink("link", "../../outside", stored()).unwrap();
    let case = Case::new(&w.finish().unwrap().into_inner());
    if case.extract().is_ok() {
        let meta = fs::symlink_metadata(case.dest.join("link")).unwrap();
        assert!(meta.is_file());
        assert_eq!(case.tree(), ["case.zip", "dest", "dest/link"]);
    } else {
        case.assert_nothing_extracted();
    }
}

// ---------------------------------------------- GHSA-8hxf-qr8p-62x4 ---

fn aes_zip(content: &[u8]) -> Vec<u8> {
    let mut w = ZipWriter::new(Cursor::new(Vec::new()));
    w.start_file(
        "secret.txt",
        stored().with_aes_encryption(AesMode::Aes256, PASSWORD),
    )
    .unwrap();
    w.write_all(content).unwrap();
    w.finish().unwrap().into_inner()
}

/// Offset of the payload of the only local record (at offset 0).
fn payload_start(bytes: &[u8]) -> usize {
    let u16_at = |at: usize| usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]));
    30 + u16_at(26) + u16_at(28)
}

fn assert_refused(case: &Case) {
    assert!(case.read("secret.txt", Some(PASSWORD)).is_err(), "read");
    assert!(!case.test_passes(Some(PASSWORD)), "test");
    assert!(
        case.extract_with(Some(PASSWORD), 1024 * 1024).is_err(),
        "extract"
    );
    case.assert_nothing_extracted();
}

#[test]
fn genuine_aes_entry_still_reads_tests_and_extracts() {
    let case = Case::new(&aes_zip(b"balance: 100 USD\n"));
    assert_eq!(
        case.read("secret.txt", Some(PASSWORD)).unwrap(),
        b"balance: 100 USD\n"
    );
    assert!(case.test_passes(Some(PASSWORD)));
    case.extract_with(Some(PASSWORD), 1024 * 1024).unwrap();
}

/// Without the password: flip the ciphertext to chosen text, drop the authentication code,
/// put the entry at the very end of the file and declare more data than is there.
#[test]
fn forged_aes_entry_that_ends_early_is_refused() {
    const GENUINE: &[u8] = b"balance: 100 USD\n";
    const FORGED: &[u8] = b"balance: 999 USD\n";
    let genuine = aes_zip(GENUINE);
    let data = payload_start(&genuine) + 18; // salt + password verifier
    let eocd = genuine.len() - 22;
    let central = records(&genuine, CENTRAL)[0];

    let mut evil = genuine.clone();
    let copy_at = evil.len();
    evil.extend_from_slice(&genuine[..data]);
    for i in 0..GENUINE.len() {
        evil.push(genuine[data + i] ^ GENUINE[i] ^ FORGED[i]);
    }
    let comment = (evil.len() - genuine.len()) as u16;
    evil[eocd + 20..eocd + 22].copy_from_slice(&comment.to_le_bytes());
    let declared = (28 + GENUINE.len() + 64) as u32;
    put_u32(&mut evil, central + 42, copy_at as u32);
    put_u32(&mut evil, central + 20, declared);
    put_u32(&mut evil, copy_at + 18, declared);

    assert_refused(&Case::new(&evil));
}

#[test]
fn empty_aes_entry_with_a_wrong_authentication_code_is_refused() {
    let mut bytes = aes_zip(b"");
    let tag = payload_start(&bytes) + 18;
    bytes[tag] ^= 0xff;
    assert_refused(&Case::new(&bytes));
}

// ------------------------------------- quotas of encrypted entries ---

/// AES entries `a.bin`, `b.bin` of the given size.
fn two_aes_entries(size: usize) -> Vec<u8> {
    let mut w = ZipWriter::new(Cursor::new(Vec::new()));
    for name in ["a.bin", "b.bin"] {
        w.start_file(
            name,
            stored().with_aes_encryption(AesMode::Aes256, PASSWORD),
        )
        .unwrap();
        w.write_all(&vec![7u8; size]).unwrap();
    }
    w.finish().unwrap().into_inner()
}

/// The declared sizes are readable without the password: refused at preflight, so not even
/// the first entry is written.
#[test]
fn aes_entries_over_the_total_limit_are_refused_before_writing() {
    let case = Case::new(&two_aes_entries(600));
    let refused = case.extract_with(Some(PASSWORD), 1000).unwrap_err();
    assert_eq!(refused.code, Code::LimitExceeded);
    case.assert_nothing_extracted();
}

/// Declared sizes that lie (too small) get past preflight but never past the total limit.
#[test]
fn aes_entry_with_a_lying_size_stays_within_the_total_limit() {
    let mut bytes = two_aes_entries(600);
    for central in records(&bytes, CENTRAL) {
        put_u32(&mut bytes, central + 24, 3);
    }
    let case = Case::new(&bytes);
    assert!(case.extract_with(Some(PASSWORD), 1000).is_err());
    case.assert_nothing_extracted();
}

// ------------------------- truncated reads and compressed AES data ---

#[test]
fn truncated_read_of_an_aes_entry_checks_the_whole_entry_first() {
    let content = vec![b'x'; 200_000];
    let genuine = aes_zip(&content);
    let read = |bytes: &[u8]| {
        let case = Case::new(bytes);
        let mut out = Vec::new();
        ZipProvider::new()
            .read(
                &ArchiveReadRequest {
                    location: Location::Archive {
                        archive_path: case.archive.to_string_lossy().into_owned(),
                        member_path: MemberPath::parse("secret.txt").unwrap(),
                    },
                    max_bytes: 10,
                    password: Some(PASSWORD.to_owned()),
                },
                &mut |chunk| {
                    out.extend_from_slice(chunk);
                    Ok(())
                },
            )
            .map(|truncated| (truncated, out))
    };
    assert_eq!(read(&genuine).unwrap(), (true, content[..10].to_vec()));
    let mut tampered = genuine.clone();
    let tag_end = records(&tampered, CENTRAL)[0];
    tampered[tag_end - 1] ^= 0xff;
    assert_eq!(read(&tampered).unwrap_err().code, Code::CorruptArchive);
}

#[test]
fn deflated_aes_entry_with_a_wrong_authentication_code_is_refused() {
    let mut w = ZipWriter::new(Cursor::new(Vec::new()));
    w.start_file(
        "secret.txt",
        SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .with_aes_encryption(AesMode::Aes256, PASSWORD),
    )
    .unwrap();
    w.write_all(&b"balance: 100 USD\n".repeat(20_000)).unwrap();
    let mut bytes = w.finish().unwrap().into_inner();
    assert!(bytes.len() < 100_000, "deflated");
    let genuine = Case::new(&bytes);
    assert!(genuine.test_passes(Some(PASSWORD)));
    genuine.extract_with(Some(PASSWORD), 1024 * 1024).unwrap();
    let tag_end = records(&bytes, CENTRAL)[0];
    bytes[tag_end - 1] ^= 0xff;
    assert_refused(&Case::new(&bytes));
}

// -------------------------------------------------- name encodings ---

/// A name without the UTF-8 flag that is not valid UTF-8 is still CP437, and the member can
/// be listed, read and extracted under the decoded name.
#[test]
fn cp437_name_is_listed_read_and_extracted() {
    let mut bytes = zip_of(&[("caf_.txt", b"coffee")]);
    for (signature, name_at) in [(LOCAL, 30), (CENTRAL, 46)] {
        let at = records(&bytes, signature)[0] + name_at + 3;
        bytes[at] = 0x82; // CP437 e-acute
    }
    let case = Case::new(&bytes);
    assert_eq!(case.listed().unwrap(), ["caf\u{e9}.txt"]);
    assert_eq!(case.read("caf\u{e9}.txt", None).unwrap(), b"coffee");
    case.extract().unwrap();
    assert_eq!(
        fs::read(case.dest.join("caf\u{e9}.txt")).unwrap(),
        b"coffee"
    );
}

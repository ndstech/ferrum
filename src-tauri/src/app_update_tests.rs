//! FER-609 end to end: the real check, download and signature verification of the plugin against
//! a local server, with a key pair made for the test run (never written anywhere) and a fake
//! installer launcher. Nothing is installed.

use super::*;

use std::io::{Cursor, Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;

use base64::Engine;
use tauri::test::{MockRuntime, mock_builder, mock_context, noop_assets};

/// The mock app links the menu code, which imports `TaskDialogIndirect`. Only version 6 of the
/// common controls has it, so this test binary (never the shipped app, which gets its manifest
/// from tauri-build) declares that dependency; without it the process does not even start.
#[cfg(all(windows, target_env = "msvc"))]
mod common_controls_v6 {
    const DIRECTIVE: &[u8] = b" /MANIFESTDEPENDENCY:\"type='win32' \
        name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' \
        publicKeyToken='6595b64144ccf1df' language='*'\" ";

    #[used]
    #[unsafe(link_section = ".drectve")]
    static LINKER: [u8; DIRECTIVE.len()] = {
        let mut bytes = [0; DIRECTIVE.len()];
        let mut i = 0;
        while i < bytes.len() {
            bytes[i] = DIRECTIVE[i];
            i += 1;
        }
        bytes
    };
}

const CURRENT: &str = "1.0.0";
const INSTALLER: &[u8] = b"MZ pretend installer, never executed";

struct Keys(minisign::KeyPair);

fn b64(text: String) -> String {
    base64::engine::general_purpose::STANDARD.encode(text)
}

impl Keys {
    fn new() -> Self {
        Self(minisign::KeyPair::generate_unencrypted_keypair().expect("throwaway key"))
    }

    fn public(&self) -> String {
        b64(self.0.pk.to_box().expect("public key box").into_string())
    }

    /// A signature in the form the Tauri CLI writes: base64 of the whole `.sig` file.
    fn sign(&self, data: &[u8], signed_version: Option<&str>) -> String {
        let mut comment = "timestamp:1700000000\tfile:Ferrum_setup.exe".to_owned();
        if let Some(version) = signed_version {
            comment.push_str("\tversion:");
            comment.push_str(version);
        }
        let signature = minisign::sign(
            Some(&self.0.pk),
            &self.0.sk,
            Cursor::new(data),
            Some(&comment),
            Some("test signature"),
        )
        .expect("sign");
        b64(signature.into_string())
    }
}

struct Server {
    base: String,
    requests: Arc<Mutex<Vec<String>>>,
}

impl Server {
    /// Serves `latest.json` (announcing `version`, with `signature`) and `installer` over HTTP.
    fn start(version: &str, signature: Option<&str>, installer: &[u8]) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let base = format!("http://{}", listener.local_addr().expect("address"));
        let mut platform = serde_json::json!({ "url": format!("{base}/setup.exe") });
        if let Some(signature) = signature {
            platform["signature"] = signature.into();
        }
        let manifest = serde_json::json!({
            "version": version,
            "notes": "<img src=x onerror=alert(1)> **notes**",
            "platforms": { "windows-x86_64": platform },
        })
        .to_string();
        let installer = installer.to_vec();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&requests);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut head = Vec::new();
                let mut chunk = [0u8; 1024];
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => head.extend_from_slice(&chunk[..n]),
                    }
                }
                let head = String::from_utf8_lossy(&head).into_owned();
                let body: &[u8] = if head.starts_with("GET /latest.json ") {
                    manifest.as_bytes()
                } else {
                    &installer
                };
                log.lock().unwrap().push(head);
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(body);
            }
        });
        Self { base, requests }
    }

    fn endpoint(&self) -> String {
        format!("{}/latest.json", self.base)
    }

    fn requested(&self) -> Vec<String> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .map(|head| head.lines().next().unwrap_or_default().to_owned())
            .collect()
    }
}

fn app() -> tauri::App<MockRuntime> {
    let mut context = mock_context(noop_assets());
    context.config_mut().plugins.0.insert(
        "updater".to_owned(),
        serde_json::json!({ "pubkey": "", "requireSignedVersion": true }),
    );
    context.package_info_mut().version = CURRENT.parse().expect("version");
    mock_builder()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .build(context)
        .expect("mock app")
}

/// Bytes the fake installer launcher received, if it ran.
type Launched = Arc<Mutex<Option<Vec<u8>>>>;

fn check(app: &tauri::App<MockRuntime>, state: &UpdateState) -> Result<Option<Offer>, FsError> {
    tauri::async_runtime::block_on(check_in(app.handle(), state))
}

fn install(state: &UpdateState) -> (Result<(), FsError>, Launched) {
    let launched: Launched = Arc::default();
    let seen = Arc::clone(&launched);
    let result = tauri::async_runtime::block_on(install_in(
        state,
        || Ok::<(), Vec<&'static str>>(()),
        move |_, bytes| {
            *seen.lock().unwrap() = Some(bytes.to_vec());
            Ok(())
        },
    ));
    (result, launched)
}

fn state_for(keys: &Keys, server: &Server) -> UpdateState {
    UpdateState::new(Some(Channel::local(
        &keys.public(),
        &server.endpoint(),
        false,
    )))
}

fn assert_refused_at_install(state: &UpdateState) {
    let (result, launched) = install(state);
    assert_eq!(
        result.expect_err("refused").message,
        "The update could not be verified and was not installed"
    );
    assert!(launched.lock().unwrap().is_none(), "nothing may be run");
}

#[test]
fn a_correctly_signed_newer_version_is_installed() {
    let keys = Keys::new();
    let signature = keys.sign(INSTALLER, Some("9.9.9"));
    let server = Server::start("9.9.9", Some(&signature), INSTALLER);
    let state = state_for(&keys, &server);
    let app = app();

    let offer = check(&app, &state).expect("check").expect("an update");
    assert_eq!(offer.version, "9.9.9");
    assert_eq!(offer.notes, "<img src=x onerror=alert(1)> **notes**");
    assert_eq!(
        server.requested(),
        ["GET /latest.json HTTP/1.1"],
        "nothing is downloaded before install, and the request names nothing about this PC"
    );
    let head = server.requests.lock().unwrap()[0].to_lowercase();
    for header in head.lines().skip(1).filter(|l| !l.is_empty()) {
        let name = header.split(':').next().unwrap();
        assert!(
            ["accept", "user-agent", "host"].contains(&name),
            "unexpected request header: {header}"
        );
    }

    let (result, launched) = install(&state);
    result.expect("install");
    assert_eq!(launched.lock().unwrap().as_deref(), Some(INSTALLER));
}

#[test]
fn an_altered_installer_is_refused() {
    let keys = Keys::new();
    let signature = keys.sign(INSTALLER, Some("9.9.9"));
    let server = Server::start("9.9.9", Some(&signature), b"MZ something else");
    let state = state_for(&keys, &server);
    check(&app(), &state).expect("check").expect("offered");
    assert_refused_at_install(&state);
}

#[test]
fn a_signature_of_another_key_is_refused() {
    let signature = Keys::new().sign(INSTALLER, Some("9.9.9"));
    let server = Server::start("9.9.9", Some(&signature), INSTALLER);
    let state = state_for(&Keys::new(), &server);
    check(&app(), &state).expect("check").expect("offered");
    assert_refused_at_install(&state);
}

#[test]
fn a_missing_signature_is_refused() {
    let keys = Keys::new();
    let app = app();

    let server = Server::start("9.9.9", None, INSTALLER);
    let state = state_for(&keys, &server);
    check(&app, &state).expect_err("a manifest without signature is not an update");
    let (result, launched) = install(&state);
    assert_eq!(result.expect_err("nothing found").code, ErrorCode::NotFound);
    assert!(launched.lock().unwrap().is_none());

    let server = Server::start("9.9.9", Some(""), INSTALLER);
    let state = state_for(&keys, &server);
    check(&app, &state).expect("check").expect("offered");
    let (result, launched) = install(&state);
    result.expect_err("empty signature");
    assert!(launched.lock().unwrap().is_none());
}

#[test]
fn the_same_and_a_lower_version_are_not_updates() {
    let keys = Keys::new();
    let app = app();
    for version in [CURRENT, "0.9.0"] {
        let signature = keys.sign(INSTALLER, Some(version));
        let server = Server::start(version, Some(&signature), INSTALLER);
        let state = state_for(&keys, &server);
        assert_eq!(check(&app, &state).expect("check"), None, "{version}");
        let (result, launched) = install(&state);
        assert_eq!(result.expect_err("nothing").code, ErrorCode::NotFound);
        assert!(launched.lock().unwrap().is_none());
        assert_eq!(server.requested().len(), 1, "nothing downloaded");
    }
}

/// The manifest is not signed: an old signed build announced as new must not pass.
#[test]
fn an_old_signed_build_announced_as_new_is_refused() {
    let keys = Keys::new();
    let app = app();
    for signed in [Some("0.9.0"), None] {
        let signature = keys.sign(INSTALLER, signed);
        let server = Server::start("9.9.9", Some(&signature), INSTALLER);
        let state = state_for(&keys, &server);
        check(&app, &state).expect("check").expect("offered");
        assert_refused_at_install(&state);
    }
}

#[test]
fn the_production_transport_refuses_plain_http() {
    let keys = Keys::new();
    let server = Server::start("9.9.9", Some("unused"), INSTALLER);
    let state = UpdateState::new(Some(Channel::local(
        &keys.public(),
        &server.endpoint(),
        true,
    )));
    check(&app(), &state).expect_err("plain HTTP");
    assert!(server.requested().is_empty(), "no request may leave");
}

#[test]
fn without_a_key_there_is_no_request_and_no_install() {
    let state = UpdateState::new(None);
    let app = app();
    assert_eq!(
        check(&app, &state).expect_err("off").code,
        ErrorCode::Unsupported
    );
    let (result, launched) = install(&state);
    assert_eq!(result.expect_err("off").code, ErrorCode::Unsupported);
    assert!(launched.lock().unwrap().is_none());
}

#[test]
fn running_jobs_block_the_install_before_and_after_the_download() {
    let keys = Keys::new();
    let signature = keys.sign(INSTALLER, Some("9.9.9"));
    let app = app();
    for (blocked_from, requests) in [(0, 1), (1, 2)] {
        let server = Server::start("9.9.9", Some(&signature), INSTALLER);
        let state = state_for(&keys, &server);
        check(&app, &state).expect("check").expect("offered");
        let asked = AtomicUsize::new(0);
        let error = tauri::async_runtime::block_on(install_in(
            &state,
            || {
                if asked.fetch_add(1, Ordering::SeqCst) >= blocked_from {
                    Err(vec!["copy", "sync"])
                } else {
                    Ok(())
                }
            },
            |_, _| panic!("the installer must not start"),
        ))
        .expect_err("busy");
        assert_eq!(error.code, ErrorCode::Busy);
        assert!(error.message.contains("copy, sync"), "{}", error.message);
        assert_eq!(server.requested().len(), requests);
    }
}

#[test]
fn a_launcher_failure_is_reported_and_can_be_retried() {
    let keys = Keys::new();
    let signature = keys.sign(INSTALLER, Some("9.9.9"));
    let server = Server::start("9.9.9", Some(&signature), INSTALLER);
    let state = state_for(&keys, &server);
    check(&app(), &state).expect("check").expect("offered");
    let error = tauri::async_runtime::block_on(install_in(
        &state,
        || Ok::<(), Vec<&'static str>>(()),
        |_, _| Err("elevation declined".to_owned()),
    ))
    .expect_err("not started");
    assert_eq!(error.message, "The installer was not started");
    let (result, _) = install(&state);
    result.expect("a retry works");
}

fn committed_config() -> serde_json::Value {
    serde_json::from_str(include_str!("../tauri.conf.json")).expect("tauri.conf.json")
}

#[test]
fn the_channel_needs_a_key_and_an_unweakened_configuration() {
    let strict = serde_json::json!({ "pubkey": "abc", "requireSignedVersion": true });
    let channel = Channel::production(Some(&strict)).expect("configured");
    assert_eq!(channel.endpoint.as_str(), ENDPOINT);
    assert_eq!(channel.endpoint.scheme(), "https");
    assert!(channel.https_only);

    for off in [
        serde_json::json!({ "pubkey": "", "requireSignedVersion": true }),
        serde_json::json!({ "pubkey": "  ", "requireSignedVersion": true }),
        serde_json::json!({ "requireSignedVersion": true }),
        serde_json::json!({ "pubkey": "abc" }),
        serde_json::json!({ "pubkey": "abc", "requireSignedVersion": true, "allowDowngrades": true }),
        serde_json::json!({
            "pubkey": "abc",
            "requireSignedVersion": true,
            "dangerousInsecureTransportProtocol": true,
        }),
    ] {
        assert!(Channel::production(Some(&off)).is_none(), "{off}");
    }
    assert!(Channel::production(None).is_none());
}

/// Guards the committed configuration, with or without the owner's key in it.
#[test]
fn the_committed_configuration_keeps_the_checks() {
    let config = committed_config();
    let updater = &config["plugins"]["updater"];
    assert_eq!(updater["requireSignedVersion"], true);
    assert_eq!(updater["windows"]["installMode"], "passive");
    let keys: Vec<&String> = updater.as_object().expect("object").keys().collect();
    assert!(
        keys.iter()
            .all(|k| ["pubkey", "requireSignedVersion", "windows"].contains(&k.as_str())),
        "no endpoint, downgrade or dangerous option belongs here: {keys:?}"
    );
    // The plain build must not need the private key: only the release overlay asks for it.
    assert!(config["bundle"]["createUpdaterArtifacts"].is_null());
    let pubkey = updater["pubkey"].as_str().expect("pubkey");
    assert_eq!(
        Channel::production(Some(updater)).is_some(),
        !pubkey.is_empty()
    );
}

#[test]
fn the_webview_has_no_permission_of_the_updater_plugin() {
    for capability in [
        include_str!("../capabilities/default.json"),
        include_str!("../capabilities/main-destroy.json"),
    ] {
        assert!(!capability.contains("updater"));
    }
}

fn operation(kind: OperationKind, state: OperationState) -> OperationProgress {
    OperationProgress {
        operation_id: "op".into(),
        kind,
        state,
        processed_bytes: 0,
        total_bytes: None,
        processed_files: 0,
        total_files: None,
        current_path: None,
        rate_bytes_per_sec: None,
        error: None,
        failures: Vec::new(),
        queued_at_ms: None,
        finished_at_ms: None,
    }
}

#[test]
fn busy_labels_name_each_kind_once() {
    use crate::busy::Job;
    assert!(busy_labels(&[], &[], 0, false).is_empty());
    let finished = [
        operation(OperationKind::Copy, OperationState::Completed),
        operation(OperationKind::Move, OperationState::Failed),
        operation(OperationKind::Delete, OperationState::Cancelled),
    ];
    assert!(busy_labels(&[], &finished, 0, false).is_empty());
    let queue = [
        operation(OperationKind::Copy, OperationState::Running),
        operation(OperationKind::Move, OperationState::Queued),
        operation(OperationKind::Copy, OperationState::Queued),
    ];
    assert_eq!(
        busy_labels(
            &[Job::Queue, Job::Delete, Job::Archive, Job::Sync],
            &queue,
            1,
            false
        ),
        ["copy", "move", "delete", "archive", "sync"]
    );
    assert_eq!(
        busy_labels(&[Job::Queue, Job::RecycleBin], &[], 0, true),
        [
            "file operation",
            "Recycle Bin",
            "another Ferrum process (close it first)"
        ]
    );
}

#[test]
fn the_daily_check_is_due_once_a_day_and_only_when_on() {
    let day = 24 * 60 * 60;
    assert!(auto_check_due(true, None, 1_000_000));
    assert!(!auto_check_due(false, None, 1_000_000));
    assert!(!auto_check_due(true, Some(1_000_000), 1_000_000 + day - 1));
    assert!(auto_check_due(true, Some(1_000_000), 1_000_000 + day));
    // A clock set back must not silence the check for good.
    assert!(auto_check_due(true, Some(2_000_000), 1_000_000));
}

#[test]
fn the_check_time_survives_a_restart() {
    let dir = tempfile::tempdir().expect("temp");
    assert_eq!(read_stamp(dir.path()), None);
    write_stamp(&dir.path().join("data"), 42);
    assert_eq!(read_stamp(&dir.path().join("data")), Some(42));
}

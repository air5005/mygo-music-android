use super::*;
use sha2::{Digest, Sha256};
use std::{
    io::Write,
    net::{TcpListener, TcpStream},
    thread::{self, JoinHandle},
};

const TOKEN: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const FIRST_TICKET: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const FRESH_TICKET: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
const OTP_ID: &str = "synthetic_login_q3dusYgA";
const BODY: &[u8] = b"synthetic private update";

#[cfg(target_os = "windows")]
#[test]
fn installation_approval_survives_restart_and_persists_explicit_revocation() {
    use crate::platform::Platform;

    let directory = tempfile::tempdir().unwrap();
    let vault = InstallationVault::new(Platform::default(), directory.path().to_owned());
    let mut installation = vault.load_or_create().unwrap();
    assert_eq!(installation.status(), InstallationStatus::Unregistered);
    let credential = installation.credential().to_owned();
    let (client, worker) = service(4, move |step, _, request, body| {
        assert!(request.starts_with("POST /api/apps/mygo-music-rust/installation "));
        assert!(
            request
                .to_ascii_lowercase()
                .contains(&format!("authorization: bearer {credential}"))
        );
        assert_eq!(
            body,
            json!({"device_name":"Fixture PC","device_type":"desktop","build":3})
        );
        if step == 2 {
            let mut unavailable = ResponseFixture::json(json!({"error":"temporarily_unavailable"}));
            unavailable.status = "503 Service Unavailable";
            return unavailable;
        }
        let status = ["pending", "approved", "approved", "revoked"][step];
        ResponseFixture::json(json!({"id":"0123456789abcdef01234567","status":status}))
    });
    assert_eq!(
        vault
            .refresh(&client, &mut installation, "Fixture PC", "desktop", 3)
            .unwrap(),
        InstallationStatus::Pending
    );
    let mut installation = vault.load_or_create().unwrap();
    assert_eq!(installation.status(), InstallationStatus::Pending);
    assert_eq!(
        vault
            .refresh(&client, &mut installation, "Fixture PC", "desktop", 3)
            .unwrap(),
        InstallationStatus::Approved
    );
    let mut installation = vault.load_or_create().unwrap();
    assert_eq!(installation.status(), InstallationStatus::Approved);
    assert_eq!(installation.id(), Some("0123456789abcdef01234567"));
    let stored = std::fs::read(directory.path().join("licenses/installation.v1.enc")).unwrap();
    assert!(
        !stored
            .windows(64)
            .any(|window| window == installation.credential().as_bytes())
    );
    assert!(!format!("{installation:?}").contains(installation.credential()));
    assert!(
        vault
            .refresh(&client, &mut installation, "Fixture PC", "desktop", 3)
            .is_err()
    );
    assert_eq!(installation.status(), InstallationStatus::Approved);
    assert_eq!(
        vault.load_or_create().unwrap().status(),
        InstallationStatus::Approved
    );
    assert_eq!(
        vault
            .refresh(&client, &mut installation, "Fixture PC", "desktop", 3)
            .unwrap(),
        InstallationStatus::Revoked
    );
    assert_eq!(
        vault.load_or_create().unwrap().status(),
        InstallationStatus::Revoked
    );
    worker.join().unwrap();
}

#[cfg(target_os = "windows")]
#[test]
fn approved_installation_rechecks_and_downloads_using_only_its_device_credential() {
    use crate::platform::Platform;

    let directory = tempfile::tempdir().unwrap();
    let vault = InstallationVault::new(Platform::default(), directory.path().to_owned());
    let mut installation = vault.load_or_create().unwrap();
    let credential = installation.credential().to_owned();
    let (client, worker) = service(4, move |step, origin, request, body| {
        assert!(
            request
                .to_ascii_lowercase()
                .contains(&format!("authorization: bearer {credential}"))
        );
        match step {
            0 => {
                ResponseFixture::json(json!({"id":"0123456789abcdef01234567","status":"approved"}))
            }
            1 | 2 => {
                assert!(
                    request.starts_with("POST /api/apps/mygo-music-rust/installation/updates ")
                );
                assert_eq!(body, json!({"current_build":5}));
                let ticket = if step == 1 {
                    FIRST_TICKET
                } else {
                    FRESH_TICKET
                };
                let mut reply = decision(origin, ticket);
                reply["download_url"] = json!(format!(
                    "{origin}api/apps/mygo-music-rust/installation/downloads/release-6?ticket={ticket}"
                ));
                reply["release"]["sha256"] = json!(format!("{:x}", Sha256::digest(BODY)));
                ResponseFixture::json(reply)
            }
            3 => {
                assert!(request.starts_with(&format!("GET /api/apps/mygo-music-rust/installation/downloads/release-6?ticket={FRESH_TICKET} ")));
                ResponseFixture::binary(vec![])
            }
            _ => unreachable!(),
        }
    });
    assert!(client.check_installation_update(&installation, 5).is_err());
    vault
        .refresh(&client, &mut installation, "Fixture PC", "desktop", 5)
        .unwrap();
    let offer = client.check_installation_update(&installation, 5).unwrap();
    let download = client
        .download_installation_update(
            &installation,
            5,
            offer.release.as_ref().unwrap(),
            directory.path(),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
    assert!(download.server_digest_verified);
    assert_eq!(std::fs::read(download.file.path()).unwrap(), BODY);
    worker.join().unwrap();
}

#[test]
fn account_and_private_release_wire_contract_rechecks_and_verifies_digest() {
    let (client, worker) = service(7, |index, origin, request, body| {
        let headers = request.to_ascii_lowercase();
        let bearer = format!("authorization: bearer {TOKEN}");
        if matches!(index, 2..=4 | 6) {
            assert!(headers.contains(&bearer));
        } else {
            assert!(!headers.contains("authorization:"));
        }
        match index {
            0 => {
                assert!(request.starts_with("POST /api/auth/challenges "));
                assert_eq!(
                    body,
                    json!({"channel":"email","target":"fixture@example.invalid","purpose":"login"})
                );
                ResponseFixture::json(json!({"challenge_id":OTP_ID}))
            }
            1 => {
                assert!(request.starts_with("POST /api/auth/verify "));
                assert_eq!(
                    body,
                    json!({"challenge_id":OTP_ID,"code":"123456","client":"app","purpose":"login"})
                );
                ResponseFixture::json(json!({"token":TOKEN,"expires_in":3600}))
            }
            2 => {
                assert!(request.starts_with("GET /api/me "));
                ResponseFixture::json(
                    json!({"user":{"id":"fixture","identities":[{"target":"fixture@example.invalid"}]},"teams":[{"id":"team-1","name":"Fixture"}]}),
                )
            }
            3 | 4 => {
                assert!(request.starts_with("POST /api/apps/updates "));
                assert_eq!(
                    body,
                    json!({"team_id":"team-1","app_id":"mygo-music-rust","platform":"windows","channel":"private","current_build":5})
                );
                let mut reply = decision(
                    origin,
                    if index == 3 {
                        FIRST_TICKET
                    } else {
                        FRESH_TICKET
                    },
                );
                reply["release"]["sha256"] = json!(format!("{:x}", Sha256::digest(BODY)));
                ResponseFixture::json(reply)
            }
            5 => {
                assert!(request.starts_with(&format!(
                    "GET /api/downloads/release-6?ticket={FRESH_TICKET} "
                )));
                let digest = base64::engine::general_purpose::STANDARD.encode(Sha256::digest(BODY));
                ResponseFixture::binary(vec![(
                    "Content-Digest".into(),
                    format!("sha-256=:{digest}:"),
                )])
            }
            6 => {
                assert!(request.starts_with("POST /api/auth/logout "));
                assert_eq!(body, json!({}));
                ResponseFixture::json(json!({"ok":true}))
            }
            _ => unreachable!(),
        }
    });
    let challenge = client
        .request_code(LoginChannel::Email, " fixture@example.invalid ")
        .unwrap();
    let session = client.verify(&challenge, "123456").unwrap();
    assert!(!session.is_expired() && !format!("{session:?}").contains(TOKEN));
    let account = client.profile(&session).unwrap();
    assert_eq!(account.account_label, "fixture@example.invalid");
    let team = &account.teams[0];
    let update = client.check(&session, &team.id, 5).unwrap();
    assert!(update.has_download() && !format!("{update:?}").contains(FIRST_TICKET));
    let dir = tempfile::tempdir().unwrap();
    let file = client
        .download(
            &session,
            &team.id,
            5,
            update.release.as_ref().unwrap(),
            dir.path(),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
    assert!(file.server_digest_verified);
    assert_eq!(file.sha256, <[u8; 32]>::from(Sha256::digest(BODY)));
    assert_eq!(std::fs::read(file.file.path()).unwrap(), BODY);
    client.logout(&session).unwrap();
    worker.join().unwrap();
}

#[cfg(target_os = "windows")]
#[test]
fn jamendo_relay_sends_only_the_installation_credential_and_accepts_a_large_playlist() {
    let directory = tempfile::tempdir().unwrap();
    let vault = InstallationVault::new(
        crate::platform::Platform::default(),
        directory.path().into(),
    );
    let mut installation = vault.load_or_create().unwrap();
    let credential = installation.credential().to_owned();
    let input = json!({"operation":"playlist","id":"123"});
    let expected = input.clone();
    let (client, worker) = service(2, move |step, _, request, body| {
        assert!(
            request
                .to_ascii_lowercase()
                .contains(&format!("authorization: bearer {credential}"))
        );
        if step == 0 {
            return ResponseFixture::json(
                json!({"id":"0123456789abcdef01234567","status":"approved"}),
            );
        }
        assert!(request.starts_with("POST /api/apps/mygo-music-rust/installation/jamendo "));
        assert_eq!(body, expected);
        ResponseFixture::json(json!({"results": ["a".repeat(260 * 1024)]}))
    });
    assert!(client.query_jamendo(&installation, input.clone()).is_err());
    vault
        .refresh(&client, &mut installation, "Fixture PC", "desktop", 14)
        .unwrap();
    let result = client.query_jamendo(&installation, input).unwrap();
    assert_eq!(result["results"][0].as_str().unwrap().len(), 260 * 1024);
    worker.join().unwrap();
}

#[test]
fn legacy_download_uses_exact_tls_payload_length_and_a_local_digest() {
    let (client, worker) = service(2, |index, origin, request, _| {
        if index == 0 {
            ResponseFixture::json(decision(origin, FRESH_TICKET))
        } else {
            assert!(request.contains(FRESH_TICKET));
            ResponseFixture::binary(vec![])
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let file = client
        .download(
            &session(),
            "team-1",
            5,
            &selected(),
            dir.path(),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
    assert!(!file.server_digest_verified);
    assert_eq!(file.sha256, <[u8; 32]>::from(Sha256::digest(BODY)));
    worker.join().unwrap();
}

#[test]
fn requires_declared_size_and_rejects_any_malformed_digest() {
    use reqwest::header::HeaderValue;

    assert!(parse_origin("http://auth.example.invalid/").is_err());
    assert!(parse_origin("https://auth.example.invalid/team/").is_err());
    assert!(parse_origin("https://auth.example.invalid:8443/").is_ok());

    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static(BINARY));
    assert!(matches!(binary_size(&headers), Err(AuthError::Integrity)));
    headers.insert(CONTENT_LENGTH, HeaderValue::from_static("42"));
    assert_eq!(binary_size(&headers).unwrap(), 42);
    headers.insert(CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    assert!(matches!(binary_size(&headers), Err(AuthError::Integrity)));
    headers.insert(
        "content-digest",
        HeaderValue::from_static("sha-256=:not-a-sha256:"),
    );
    assert!(matches!(
        content_digest(&headers),
        Err(AuthError::Integrity)
    ));
    assert!(matches!(
        hex_digest(Some("sha256:not-a-sha256")),
        Err(AuthError::Integrity)
    ));
    assert!(matches!(
        merge_digests([Some([1; 32]), Some([2; 32])]),
        Err(AuthError::Integrity)
    ));
}

#[test]
fn refuses_off_origin_paths_changed_release_redirects_and_bad_digest() {
    let origin = Url::parse("https://auth.example.invalid/").unwrap();
    for invalid in [
        format!("https://auth.example.invalid.other/api/downloads/release-6?ticket={FRESH_TICKET}"),
        format!("https://auth.example.invalid:444/api/downloads/release-6?ticket={FRESH_TICKET}"),
        format!("https://auth.example.invalid/api/downloads/release-7?ticket={FRESH_TICKET}"),
        format!(
            "https://auth.example.invalid/api/downloads/release-6?ticket={FRESH_TICKET}&option=extra"
        ),
        format!("https://user@auth.example.invalid/api/downloads/release-6?ticket={FRESH_TICKET}"),
    ] {
        assert!(ticket_url(&origin, ACCOUNT_DOWNLOADS, "release-6", &invalid).is_err());
    }
    let account_url = format!("{origin}api/downloads/release-6?ticket={FRESH_TICKET}");
    assert!(ticket_url(&origin, INSTALLATION_DOWNLOADS, "release-6", &account_url).is_err());
    let dir = tempfile::tempdir().unwrap();
    let (client, worker) = service(1, |_, origin, _, _| {
        let mut changed = decision(origin, FRESH_TICKET);
        changed["release"]["build"] = json!(7);
        ResponseFixture::json(changed)
    });
    let cancel = AtomicBool::new(false);
    assert!(matches!(
        client.download(
            &session(),
            "team-1",
            5,
            &selected(),
            dir.path(),
            &cancel,
            |_| {}
        ),
        Err(AuthError::ReleaseChanged)
    ));
    worker.join().unwrap();

    let (client, worker) = service(2, |index, origin, _, _| {
        if index == 0 {
            ResponseFixture::json(decision(origin, FRESH_TICKET))
        } else {
            ResponseFixture {
                status: "302 Found",
                headers: vec![("Location".into(), format!("{origin}different"))],
                body: Vec::new(),
            }
        }
    });
    assert!(matches!(
        client.download(
            &session(),
            "team-1",
            5,
            &selected(),
            dir.path(),
            &cancel,
            |_| {}
        ),
        Err(AuthError::Rejected { status: 302, .. })
    ));
    worker.join().unwrap();

    let (client, worker) = service(2, |index, origin, _, _| {
        if index == 0 {
            ResponseFixture::json(decision(origin, FRESH_TICKET))
        } else {
            let digest = base64::engine::general_purpose::STANDARD.encode([0; 32]);
            ResponseFixture::binary(vec![(
                "Content-Digest".into(),
                format!("sha-256=:{digest}:"),
            )])
        }
    });
    assert!(matches!(
        client.download(
            &session(),
            "team-1",
            5,
            &selected(),
            dir.path(),
            &cancel,
            |_| {}
        ),
        Err(AuthError::Integrity)
    ));
    worker.join().unwrap();
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

fn selected() -> PrivateRelease {
    PrivateRelease {
        id: "release-6".into(),
        version: "0.2.0".into(),
        build: 6,
        published_at: None,
    }
}

fn session() -> Session {
    Session::from_parts(TOKEN.into(), unix_now() + 3600).unwrap()
}

fn decision(origin: &Url, ticket: &str) -> Value {
    json!({"allowed":true,"reason":"update_available","release":{"id":"release-6","version":"0.2.0","platform":"windows","channel":"private","build":6},"download_url":format!("{origin}api/downloads/release-6?ticket={ticket}")})
}

struct ResponseFixture {
    status: &'static str,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl ResponseFixture {
    fn json(body: Value) -> Self {
        Self {
            status: "200 OK",
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: serde_json::to_vec(&body).unwrap(),
        }
    }

    fn binary(mut headers: Vec<(String, String)>) -> Self {
        headers.push(("Content-Type".into(), "application/octet-stream".into()));
        Self {
            status: "200 OK",
            headers,
            body: BODY.to_vec(),
        }
    }
}

fn service(
    count: usize,
    handle: impl Fn(usize, &Url, &str, Value) -> ResponseFixture + Send + 'static,
) -> (AuthorizationClient, JoinHandle<()>) {
    let server = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    server.set_nonblocking(true).unwrap();
    let origin = Url::parse(&format!("http://{}/", server.local_addr().unwrap())).unwrap();
    let client = AuthorizationClient {
        origin: origin.clone(),
        target: Target::Windows,
        client: http_client(false).unwrap(),
    };
    let thread = thread::spawn(move || {
        for index in 0..count {
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut socket = loop {
                match server.accept() {
                    Ok((socket, _)) => break socket,
                    Err(error)
                        if error.kind() == io::ErrorKind::WouldBlock
                            && Instant::now() < deadline =>
                    {
                        thread::sleep(Duration::from_millis(2))
                    }
                    Err(error) => panic!("Missing fixture connection: {error}"),
                }
            };
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let (headers, body) = request(&mut socket);
            let response = handle(index, &origin, &headers, body);
            write!(
                socket,
                "HTTP/1.1 {}\r\nConnection: close\r\nContent-Length: {}\r\n",
                response.status,
                response.body.len()
            )
            .unwrap();
            for (key, value) in response.headers {
                write!(socket, "{key}: {value}\r\n").unwrap();
            }
            socket.write_all(b"\r\n").unwrap();
            socket.write_all(&response.body).unwrap();
        }
    });
    (client, thread)
}

fn request(socket: &mut TcpStream) -> (String, Value) {
    let mut headers = Vec::new();
    let mut byte = [0; 1];
    while !headers.ends_with(b"\r\n\r\n") {
        assert!(headers.len() < 16384);
        socket.read_exact(&mut byte).unwrap();
        headers.push(byte[0]);
    }
    let headers = String::from_utf8(headers).unwrap();
    let length = headers
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().unwrap())
        })
        .unwrap_or(0);
    let mut body = vec![0; length];
    socket.read_exact(&mut body).unwrap();
    let body = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body).unwrap()
    };
    (headers, body)
}

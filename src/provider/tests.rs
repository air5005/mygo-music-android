use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
    path::Path,
    thread,
    time::Duration,
};

use super::Provider;
use serde_json::{Value, json};

#[test]
fn builtin_jamendo_supports_tracks_and_playlists_and_prompts_for_a_client_id() {
    let root = tempfile::tempdir().unwrap();
    let jamendo = Provider::builtin_public(root.path())
        .into_iter()
        .find(|provider| provider.id == "jamendo")
        .expect("Jamendo should appear in the built-in source picker");
    assert!(jamendo.can("search") && jamendo.can("stream") && jamendo.can("playlists"));
    assert!(
        jamendo
            .settings
            .iter()
            .any(|setting| setting.label == "Jamendo Client ID")
    );
    assert!(matches!(jamendo.search("jazz", 0), Err(error) if error.contains("Client ID")));
}

#[cfg(target_os = "windows")]
#[test]
fn source_sign_in_delivers_prompt_and_seals_account_state() {
    use std::sync::{Arc, atomic::AtomicBool, mpsc};
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("kugou-lite");
    fs::create_dir(&folder).unwrap();
    fs::write(
        folder.join("plugin.json"),
        br#"{"id":"kugou-lite","name":"Test","version":"1.0.0","main":"index.js"}"#,
    )
    .unwrap();
    fs::write(
        folder.join("index.js"),
        br#"
        export async function signIn() {
            host.signInPrompt({qr:"https://example.invalid/test",text:"scan"});
            await new Promise(resolve => setTimeout(resolve, 15));
            const account = {id:"test",name:"Fixture",page:"me"};
            host.storage.set("auth", {token:"fixture-secret-token"});
            host.storage.set("account", account);
            host.storage.set("public", 1);
            setTimeout(() => {}, 60000);
            return account;
        }
        export function account() { return host.storage.get("account") || null; }
        export function signOut() { host.storage.remove("auth"); host.storage.remove("account"); }
    "#,
    )
    .unwrap();
    let provider = Provider::load(root.path(), &folder).unwrap();
    assert!(provider.can_sign_in());
    let (tx, rx) = mpsc::channel();
    let started = std::time::Instant::now();
    let account = provider
        .sign_in(super::LoginInteraction {
            cancel: Arc::new(AtomicBool::new(false)),
            show: Arc::new(move |prompt| tx.send(prompt).unwrap()),
        })
        .unwrap();
    assert_eq!(account.name, "Fixture");
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_eq!(rx.try_recv().unwrap().qr, "https://example.invalid/test");
    let public = fs::read_to_string(provider.data_dir.join("storage.json")).unwrap();
    assert_eq!(public, r#"{"public":1}"#);
    let encrypted = fs::read(provider.data_dir.join("account.v1.enc")).unwrap();
    assert!(
        !encrypted
            .windows(b"fixture-secret-token".len())
            .any(|part| part == b"fixture-secret-token")
    );
    let reopened = Provider::discover(root.path()).unwrap().remove(0);
    assert_eq!(reopened.account().unwrap().unwrap().name, "Fixture");
    reopened.sign_out().unwrap();
    assert!(reopened.account().unwrap().is_none());
    let cancel = Arc::new(AtomicBool::new(false));
    let signal = cancel.clone();
    assert!(
        reopened
            .sign_in(super::LoginInteraction {
                cancel,
                show: Arc::new(move |_| signal.store(true, std::sync::atomic::Ordering::Release)),
            })
            .is_err()
    );
    assert!(reopened.account().unwrap().is_none());
}

#[cfg(target_os = "windows")]
#[test]
#[ignore = "requests anonymous sign-in QR codes from the pinned source plugins"]
fn live_source_sign_in_qr_prompts() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let archives = std::env::var_os("MYGO_TEST_PINNED_STARTERS").unwrap();
    let root = tempfile::tempdir().unwrap();
    let plugins = super::starters::test_archives(Path::new(&archives), root.path()).unwrap();
    let result = thread::scope(|scope| {
        let checks: Vec<_> = plugins
            .into_iter()
            .filter(Provider::can_sign_in)
            .map(|provider| {
                scope.spawn(move || {
                    let id = provider.id.clone();
                    let got_qr = Arc::new(AtomicBool::new(false));
                    let cancel = Arc::new(AtomicBool::new(false));
                    let (done, finished) = std::sync::mpsc::channel();
                    let watchdog = cancel.clone();
                    thread::spawn(move || {
                        if finished.recv_timeout(Duration::from_secs(25)).is_err() {
                            watchdog.store(true, Ordering::Release);
                        }
                    });
                    let show = {
                        let got_qr = got_qr.clone();
                        let cancel = cancel.clone();
                        Arc::new(move |prompt: super::LoginPrompt| {
                            if !prompt.qr.is_empty() {
                                got_qr.store(true, Ordering::Release);
                                cancel.store(true, Ordering::Release);
                            }
                        })
                    };
                    let result = provider.sign_in(super::LoginInteraction { cancel, show });
                    let _ = done.send(());
                    let shown = got_qr.load(Ordering::Acquire);
                    eprintln!(
                        "{id}: {}",
                        if shown {
                            "二维码已收到"
                        } else {
                            "二维码未收到"
                        }
                    );
                    (id, shown, result.err())
                })
            })
            .collect();
        checks
            .into_iter()
            .map(|task| task.join().unwrap())
            .collect::<Vec<_>>()
    });
    for (id, shown, error) in &result {
        let diagnostic = if *shown {
            ""
        } else {
            error
                .as_deref()
                .unwrap_or("No QR")
                .lines()
                .next()
                .unwrap_or("")
        };
        eprintln!("{id} QR: {shown} {diagnostic}");
    }
    assert_eq!(result.len(), 5);
    assert!(result.iter().all(|(_, shown, _)| *shown));
}

#[test]
fn rust_fetch_transmits_binary_request_and_reads_binary_response() {
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    socket.set_nonblocking(true).unwrap();
    let url = format!("http://127.0.0.1:{}/", socket.local_addr().unwrap().port());
    let server = thread::spawn(move || {
        let deadline = std::time::Instant::now() + Duration::from_secs(6);
        let mut peer = loop {
            match socket.accept() {
                Ok((peer, _)) => break peer,
                Err(error)
                    if error.kind() == std::io::ErrorKind::WouldBlock
                        && std::time::Instant::now() < deadline =>
                {
                    thread::sleep(Duration::from_millis(5))
                }
                Err(error) => panic!("plugin fetch never connected: {error}"),
            }
        };
        peer.set_nonblocking(false).unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(6))).unwrap();
        let mut data = Vec::new();
        let mut byte = [0; 1];
        while !data.ends_with(b"\r\n\r\n") && data.len() < 8000 {
            peer.read_exact(&mut byte).unwrap();
            data.push(byte[0]);
        }
        let mut body = [0; 3];
        peer.read_exact(&mut body).unwrap();
        assert_eq!(body, [17, 0, 255]);
        peer.write_all(
            b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nSet-Cookie: first=1; Expires=Wed, 09 Jun 2027 10:18:14 GMT\r\nSet-Cookie: second=2\r\nConnection: close\r\n\r\n\x01\x00\xef",
        )
        .unwrap();
    });
    let root = tempfile::tempdir().unwrap();
    let fixture = root.path().join("binary");
    fs::create_dir(&fixture).unwrap();
    fs::write(fixture.join("plugin.json"), br#"{"id":"binary","name":"Binary","version":"1.0.0","main":"index.js","permissions":{"network":["127.0.0.1"]}}"#).unwrap();
    fs::write(fixture.join("index.js"), br#"
        export async function search({query: url}) {
            const response = await fetch(new URL(url), {method: "POST", body: new Uint8Array([17, 0, 255])});
            return { bytes: Array.from(new Uint8Array(await response.arrayBuffer())), cookies: response.headers.getSetCookie() };
        }
    "#).unwrap();
    let plugin = Provider::discover(root.path()).unwrap().remove(0);
    assert_eq!(
        plugin.call("search", json!({"query":url})).unwrap(),
        json!({"bytes":[1,0,239],"cookies":["first=1; Expires=Wed, 09 Jun 2027 10:18:14 GMT","second=2"]})
    );
    server.join().unwrap();
}

#[test]
fn replays_original_demo_plugin_search_lyrics_and_persistent_likes() {
    // Captured with Go at 74de49374c3b9f665973d83b60bec5576ef1c3c6.
    let original: Value =
        serde_json::from_str(include_str!("../../tests/fixtures/provider-demo-go.json")).unwrap();
    let checkout =
        Path::new(env!("CARGO_MANIFEST_DIR")).join(".reference/upstream/examples/demo-plugin");
    if !checkout.join("index.js").exists() {
        eprintln!("Original checkout unavailable. See README for the replay command.");
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let demo = root.path().join("demo");
    fs::create_dir(&demo).unwrap();
    for name in ["plugin.json", "index.js", "tone.mp3"] {
        fs::copy(checkout.join(name), demo.join(name)).unwrap();
    }
    let plugin = Provider::discover(root.path()).unwrap().remove(0);
    assert!(plugin.can("search"));
    let mut raw_search = plugin
        .call(
            "search",
            json!({"query":"song", "kind":"tracks", "offset":0}),
        )
        .unwrap();
    let wire_tracks = raw_search["tracks"].as_array_mut().unwrap();
    for track in wire_tracks {
        // The old music.Source adapter adds this at its API boundary. The new
        // app attaches the selected Provider ID when it converts RemoteTrack.
        track["source"] = json!(plugin.id);
    }
    // Go's SearchResult has an omitempty boolean, so false becomes absent.
    assert_eq!(
        raw_search.as_object_mut().unwrap().remove("more"),
        Some(json!(false))
    );
    assert_eq!(raw_search, original["search"]);
    let tracks = plugin.search("song", 0).unwrap().tracks;
    assert_eq!(
        tracks
            .iter()
            .map(|track| track.id.as_str())
            .collect::<Vec<_>>(),
        ["t1", "t2", "t3"]
    );
    assert_eq!(
        (
            &*tracks[0].title,
            &*tracks[0].artist,
            &*tracks[0].album,
            tracks[0].duration_ms
        ),
        ("Song 1", "The Examples", "First Album", 12000)
    );
    assert_eq!(
        plugin.lyrics("t2").unwrap().lines,
        original["lyrics"]["lines"]
    );
    assert_eq!(
        json!(plugin.stream("t1", "high").unwrap().format),
        original["format"]
    );
    plugin
        .call(
            "remotePlay",
            json!({"ids":["t1", "t2"], "start":1, "position":500}),
        )
        .unwrap();
    let remote = plugin.call("remoteState", Value::Null).unwrap();
    assert_eq!(remote["trackId"], "t2");
    assert_eq!(remote["position"], 500);
    plugin.call("like", json!({"id":"t2", "on":true})).unwrap();
    let reopened = Provider::discover(root.path()).unwrap().remove(0);
    assert_eq!(
        reopened
            .call("isLiked", json!({"ids":["t1","t2"]}))
            .unwrap(),
        original["liked"]
    );
}

#[test]
fn rust_host_blocks_unlisted_fetch_before_connection_and_handles_js_promises() {
    let root = tempfile::tempdir().unwrap();
    let fixture = root.path().join("fixture");
    fs::create_dir(&fixture).unwrap();
    fs::write(
        fixture.join("plugin.json"),
        br#"{"id":"fixture","name":"Fixture","version":"1.0.0","main":"index.js"}"#,
    )
    .unwrap();
    fs::write(
        fixture.join("index.js"),
        r#"
        export async function account() {
            await new Promise(resolve => setTimeout(resolve, 1));
            host.signInPrompt({text: "Connecting to a configured music library"});
            const query = new URLSearchParams({keyword:"音乐 live"});
            query.set("page", "2");
            return { id: atob("b2s="), name: new URL("https://example.com/").hostname, query: query.toString() };
        }
        export async function home() { return await fetch("http://127.0.0.1/"); }
        export function interactive() { return host.signInPrompt({text: "Sign in", fields: []}); }
    "#.as_bytes(),
    )
    .unwrap();
    let plugin = Provider::discover(root.path()).unwrap().remove(0);
    assert_eq!(
        plugin.call("account", json!({})).unwrap(),
        json!({"id":"ok","name":"example.com","query":"keyword=%E9%9F%B3%E4%B9%90+live&page=2"})
    );
    assert!(
        plugin
            .call("home", json!({}))
            .unwrap_err()
            .contains("network permission")
    );
    assert!(
        plugin
            .call("interactive", json!({}))
            .unwrap_err()
            .contains("interactive plugin authentication")
    );
}

#[test]
#[ignore = "requires the nine upstream pinned ZIP archives; set MYGO_TEST_PINNED_STARTERS to their directory"]
fn loads_all_original_pinned_starters() {
    let archives = std::env::var_os("MYGO_TEST_PINNED_STARTERS")
        .expect("directory containing the nine pinned ZIP files");
    let root = tempfile::tempdir().unwrap();
    let plugins = super::starters::test_archives(Path::new(&archives), root.path()).unwrap();
    for plugin in plugins {
        assert!(
            plugin.can("search") || plugin.can("stations"),
            "{}",
            plugin.id
        );
        assert!(plugin.can("stream"), "{}", plugin.id);
    }
}

#[test]
#[ignore = "uses the pinned RoamDial archive and its live public directory"]
fn roamdial_live_home_search_and_stream() {
    let archives = std::env::var_os("MYGO_TEST_PINNED_STARTERS").unwrap();
    let root = tempfile::tempdir().unwrap();
    let provider = super::starters::test_archives(Path::new(&archives), root.path())
        .unwrap()
        .into_iter()
        .find(|provider| provider.id == "roamdial")
        .unwrap();
    let started = std::time::Instant::now();
    let home = provider.catalog_home().unwrap();
    assert!(!home.tracks.is_empty() && !home.entries.is_empty());
    assert!(started.elapsed() < Duration::from_secs(30));
    let countries = home
        .entries
        .iter()
        .find(|entry| entry.id == "countries")
        .unwrap();
    let countries = provider.catalog_open(countries, 0).unwrap();
    let group = provider
        .catalog_open(countries.entries.first().unwrap(), 0)
        .unwrap();
    assert!(!group.tracks.is_empty());
    let result = provider.search("BBC", 0).unwrap();
    let track = result.tracks.first().expect("BBC station in the directory");
    let stream = provider.stream(&track.id, "high").unwrap();
    assert!(stream.url.starts_with("https://") || stream.url.starts_with("http://"));
    eprintln!(
        "RoamDial: {} homepage stations; {} BBC matches; elapsed {:?}",
        home.tracks.len(),
        result.tracks.len(),
        started.elapsed()
    );
}

#[test]
#[ignore = "exercises live third-party services; set MYGO_TEST_PINNED_STARTERS to the archive directory"]
fn smoke_live_starter_catalogs() {
    let archives = std::env::var_os("MYGO_TEST_PINNED_STARTERS")
        .expect("directory containing the nine pinned ZIP files");
    let root = tempfile::tempdir().unwrap();
    let plugins = super::starters::test_archives(Path::new(&archives), root.path()).unwrap();
    let outcomes = thread::scope(|scope| {
        plugins
            .iter()
            .map(|plugin| {
                scope.spawn(move || {
                    let query = match plugin.id.as_str() {
                        "incompetech" => "Carefree",
                        "roamdial" => "BBC",
                        "mygo-queyue" => "摇滚",
                        _ => "周杰伦",
                    };
                    let result = plugin.search(query, 0);
                    let tracks = result.as_ref().ok().map(|result| result.tracks.len());
                    match result {
                        Ok(result) => eprintln!(
                            "{}: search returned {} tracks",
                            plugin.id,
                            result.tracks.len()
                        ),
                        Err(error) => eprintln!("{}: {error}", plugin.id),
                    }
                    tracks
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|result| result.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert!(
        outcomes.iter().all(Option::is_some),
        "one or more live catalogs failed"
    );
}

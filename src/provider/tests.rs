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
            b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\n\x01\x00\xef",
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
            return Array.from(new Uint8Array(await response.arrayBuffer()));
        }
    "#).unwrap();
    let plugin = Provider::discover(root.path()).unwrap().remove(0);
    assert_eq!(
        plugin.call("search", json!({"query":url})).unwrap(),
        json!([1, 0, 239])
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
            const query = new URLSearchParams({keyword:"音乐 live"});
            query.set("page", "2");
            return { id: atob("b2s="), name: new URL("https://example.com/").hostname, query: query.toString() };
        }
        export async function home() { return await fetch("http://127.0.0.1/"); }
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

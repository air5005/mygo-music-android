use super::*;
use serde_json::{Value, json};
use std::{io::Cursor, sync::atomic::Ordering};

const PAYLOAD: &[u8] = b"a verified update fixture";

fn asset_json(version: &str, target: Target) -> Value {
    json!({
        "id": 42,
        "name": format!("mygo-music-rust-{version}-{}", target.asset_suffix()),
        "state": "uploaded",
        "size": PAYLOAD.len(),
        "digest": format!("sha256:{:x}", Sha256::digest(PAYLOAD)),
        "browser_download_url": "https://example.invalid/ignored"
    })
}

fn release_json(tag: &str, assets: Vec<Value>) -> Value {
    json!({"tag_name":tag, "name":null, "body":null, "prerelease":false, "draft":false, "assets":assets})
}

fn fixture_list(input: Value, platform: Target) -> ReleaseList {
    release_list(
        serde_json::from_value(input).unwrap(),
        &Repository::parse("air5005/mygo-music-android").unwrap(),
        platform,
        &Version::parse("1.9.0").unwrap(),
    )
}

#[test]
fn chooses_the_highest_compatible_stable_release_and_preserves_history() {
    let mut draft = release_json("v3.0.0", vec![asset_json("3.0.0", Target::WindowsX64)]);
    draft["draft"] = true.into();
    let mut wrong_digest = asset_json("1.11.0", Target::WindowsX64);
    wrong_digest["digest"] = json!("sha1:aabb");
    let list = fixture_list(
        json!([
            release_json("v1.9.0", vec![asset_json("1.9.0", Target::WindowsX64)]),
            release_json("1.10.0", vec![asset_json("1.10.0", Target::WindowsX64)]),
            release_json("v1.11.0", vec![wrong_digest]),
            release_json(
                "v2.0.0-beta.2",
                vec![asset_json("2.0.0-beta.2", Target::WindowsX64)]
            ),
            release_json("v2.0.0", vec![asset_json("2.0.0", Target::Android)]),
            draft,
            release_json("v2.01.0", vec![]),
            release_json(
                "v5.0.0",
                vec![
                    json!({"id":20,"name":"mygo-music-android-v5.0.0.apk","size":12345,"state":"uploaded"})
                ]
            ),
        ]),
        Target::WindowsX64,
    );
    assert_eq!(list.latest.as_ref().unwrap().version, "1.10.0");
    assert_eq!(
        list.history
            .iter()
            .map(|release| release.version.as_str())
            .collect::<Vec<_>>(),
        ["2.0.0", "2.0.0-beta.2", "1.11.0", "1.10.0", "1.9.0"]
    );
    assert!(list.history[0].asset.is_none());
    assert!(list.history[1].prerelease && list.history[1].is_newer_than_current());
    assert!(list.history[2].asset.is_none());
    assert!(!list.history[4].is_newer_than_current());
}

#[test]
fn requires_exact_name_state_and_sha256_and_constructs_the_download_target() {
    let version = "1.10.0+phone";
    let exact = format!("mygo-music-rust-{version}-android.apk");
    let mut wrong_name = asset_json(version, Target::Android);
    wrong_name["name"] = format!("old-{exact}").into();
    let mut unexpected_state = asset_json(version, Target::Android);
    unexpected_state["state"] = "new".into();
    let asset = fixture_list(
        json!([release_json(
            &format!("v{version}"),
            vec![
                wrong_name,
                unexpected_state,
                asset_json(version, Target::Android)
            ]
        )]),
        Target::Android,
    )
    .latest
    .unwrap()
    .asset
    .unwrap();
    assert_eq!(asset.name(), exact);
    assert_eq!(asset.size(), PAYLOAD.len() as u64);
    assert_eq!(asset.sha256(), Sha256::digest(PAYLOAD).as_slice());
    assert_eq!(asset.api_url.host_str(), Some("api.github.com"));
    assert_eq!(asset.browser_url.host_str(), Some("github.com"));
    assert!(
        asset
            .browser_url
            .path()
            .starts_with("/air5005/mygo-music-android/releases/download/")
    );
}

#[test]
fn download_origin_policy_requires_an_exact_github_https_host() {
    for allowed in [
        "https://github.com/",
        "https://release-assets.githubusercontent.com/object?signature=x",
        "https://objects.githubusercontent.com/a",
        "https://api.github.com/repos/a/b/releases/assets/42",
    ] {
        assert!(
            trusted_download_url(&Url::parse(allowed).unwrap()),
            "{allowed}"
        );
    }
    for forbidden in [
        "http://github.com/",
        "https://github.com.example.invalid/",
        "https://evil.githubusercontent.com/",
        "https://github.com:444/",
        "https://user@github.com/",
        "https://github.com/#frag",
        "https://127.0.0.1/",
    ] {
        assert!(
            !trusted_download_url(&Url::parse(forbidden).unwrap()),
            "{forbidden}"
        );
    }
    for repository in [
        "a/b/c",
        "a//b",
        "a/../",
        "a/foo?bar",
        "https://github.com/a/b",
        "a/%2F",
        "a /b",
    ] {
        assert!(Repository::parse(repository).is_err());
    }
}

#[test]
fn verifies_exact_bytes_and_digest_and_reports_progress() {
    let asset = fixture_list(
        json!([release_json(
            "v1.10.0",
            vec![asset_json("1.10.0", Target::WindowsX64)]
        )]),
        Target::WindowsX64,
    )
    .latest
    .unwrap()
    .asset
    .unwrap();
    let deadline = || Instant::now() + DOWNLOAD_TIMEOUT;
    let cancel = AtomicBool::new(false);
    let mut destination = Vec::new();
    let mut updates = Vec::new();
    verify_copy(
        Cursor::new(PAYLOAD),
        &mut destination,
        (&asset).into(),
        &cancel,
        deadline(),
        |progress| updates.push(progress),
    )
    .unwrap();
    assert_eq!(destination, PAYLOAD);
    assert_eq!(updates.first().unwrap().received, 0);
    assert_eq!(updates.last().unwrap().received, asset.size());
    let mut modified = PAYLOAD.to_vec();
    modified[0] = b'z';
    for bytes in [
        &PAYLOAD[..PAYLOAD.len() - 1],
        b"a verified update fixture!",
        modified.as_slice(),
    ] {
        assert!(matches!(
            verify_copy(
                Cursor::new(bytes),
                &mut io::sink(),
                (&asset).into(),
                &cancel,
                deadline(),
                |_| {}
            ),
            Err(UpdateError::Integrity)
        ));
    }
    assert!(matches!(
        verify_copy(
            Cursor::new(PAYLOAD),
            &mut io::sink(),
            (&asset).into(),
            &cancel,
            deadline(),
            |_| cancel.store(true, Ordering::Relaxed)
        ),
        Err(UpdateError::Cancelled)
    ));
}

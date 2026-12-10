use super::*;

#[test]
fn replays_recorded_go_lyrics_and_filename_behavior() {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("go-local-baseline.json")).unwrap();
    for case in fixture["filenames"].as_array().unwrap() {
        let path = Path::new(case["path"].as_str().unwrap());
        let (title, artist) = name_of_file(path);
        assert_eq!(title, case["title"].as_str().unwrap(), "{path:?}");
        assert_eq!(artist, case["artist"].as_str().unwrap(), "{path:?}");
    }
    for case in fixture["lyrics"].as_array().unwrap() {
        let lrc = case["lrc"].as_str().unwrap();
        let translated = case["translation"].as_str().unwrap();
        let got = build_lyrics(lrc, translated);
        let expected = case["lines"].as_array().unwrap();
        assert_eq!(got.len(), expected.len(), "{lrc:?}");
        for (line, expected) in got.iter().zip(expected) {
            assert_eq!(line.at_ms, expected["atMs"].as_u64().unwrap());
            assert_eq!(line.end_ms, expected["endMs"].as_u64().unwrap());
            assert_eq!(line.text, expected["text"].as_str().unwrap());
            assert_eq!(line.translation, expected["translation"].as_str().unwrap());
        }
    }
}

#[test]
fn natural_end_and_manual_skip_follow_different_repeat_rules() {
    let mut queue = Queue::<String>::default();
    queue.replace(vec!["a".into(), "b".into(), "c".into()], 2);
    assert_eq!(queue.next(false), None);
    assert_eq!(queue.current().map(String::as_str), Some("c"));
    assert_eq!(queue.next(true).map(String::as_str), Some("a"));
    assert_eq!(queue.previous().map(String::as_str), Some("c"));
    queue.repeat = Repeat::One;
    assert_eq!(queue.next(false).map(String::as_str), Some("c"));
    assert_eq!(queue.next(true).map(String::as_str), Some("a"));
    queue.repeat = Repeat::All;
    queue.select(2);
    assert_eq!(queue.next(false).map(String::as_str), Some("a"));
}

#[test]
fn shuffle_keeps_current_track_and_restores_original_order() {
    let mut queue = Queue::<String>::default();
    queue.replace(vec!["a".into(), "b".into(), "c".into()], 1);
    queue.toggle_shuffle();
    assert_eq!(queue.current().map(String::as_str), Some("b"));
    assert_ne!(queue.next(false).map(String::as_str), Some("b"));
    let selected = queue.current().unwrap().to_owned();
    queue.toggle_shuffle();
    assert_eq!(queue.current(), Some(&selected));
    assert_eq!(queue.items(), ["a", "b", "c"]);
    assert!(!queue.enqueue(selected));
}

#[test]
fn play_next_moves_existing_items_and_preserves_the_current_track() {
    let mut queue = Queue::<String>::default();
    queue.replace(vec!["a".into(), "b".into(), "c".into()], 1);
    assert!(queue.play_next("a".into(), |item| item == "a"));
    assert_eq!(queue.current().map(String::as_str), Some("b"));
    assert_eq!(queue.next(true).map(String::as_str), Some("a"));
    assert!(queue.play_next("d".into(), |item| item == "d"));
    assert!(!queue.play_next("a".into(), |item| item == "a"));
    assert_eq!(queue.next(true).map(String::as_str), Some("d"));
    assert_eq!(queue.next(true).map(String::as_str), Some("c"));
    assert_eq!(queue.items(), ["a", "b", "c", "d"]);
}

#[test]
fn save_round_trip_preserves_library_and_queue_position() {
    let tmp = tempfile::tempdir().unwrap();
    let audio = tmp.path().join("Artist - Song.wav");
    let waves = b"RIFF\x26\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00\x40\x1f\x00\x00\x80\x3e\x00\x00\x02\x00\x10\x00data\x02\x00\x00\x00\x00\x00";
    fs::write(&audio, waves).unwrap();
    fs::write(audio.with_extension("lrc"), "\u{feff}[00:01]做测试").unwrap();
    let mut lib = Library::open(tmp.path()).unwrap();
    assert_eq!(lib.add_paths(std::slice::from_ref(&audio)).added, 1);
    assert_eq!(lib.add_paths(&[audio]).added, 0);
    assert_eq!(lib.search("sOnG ARTIST").len(), 1);
    assert_eq!(lib.tracks[0].lyrics()[0].text, "做测试");
    let id = lib.tracks[0].id.clone();
    lib.set_liked(&id, true);
    let playlist_id = lib.create_playlist("Commute");
    assert!(lib.add_to_playlist(&playlist_id, &id));
    assert!(!lib.add_to_playlist(&playlist_id, &id));
    lib.played(&id);
    lib.session.queue.replace(vec![id.clone()], 0);
    lib.session.queue.toggle_shuffle();
    lib.session.position_ms = 500;
    lib.session.volume = 0.4;
    lib.save().unwrap();

    let loaded = Library::open(tmp.path()).unwrap();
    assert_eq!(loaded.liked, std::slice::from_ref(&id));
    assert_eq!(loaded.recent, std::slice::from_ref(&id));
    assert_eq!(loaded.playlists[0].tracks, std::slice::from_ref(&id));
    assert_eq!(loaded.session.queue.current(), Some(&id));
    assert!(loaded.session.queue.shuffle());
    assert_eq!(loaded.session.position_ms, 500);
    assert_eq!(loaded.session.volume, 0.4);
}

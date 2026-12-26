//! The match order: groups by key and BPM, the newest or nearest first.
#![allow(clippy::pedantic, clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use rbl_index::testing::{add_playlist, library_from, TestTrack};
use rbl_index::{KeyReach, Library, MatchDate, MatchSort, SortColumn, TrackSource, ViewSpec};

fn track(id: u64, key: &'static str, bpm: u32, released: &'static str) -> TestTrack {
    TestTrack { id, title: "t", key, bpm_x100: bpm, release_date: released, date_added: "2025-12-05", ..TestTrack::default() }
}

fn library() -> Library {
    library_from(&[
        track(1, "8B", 13800, "2020-01-01"),
        track(2, "8A", 13800, "2019-05-01"),
        track(3, "3A", 13800, "2026-01-01"),
        track(4, "Am", 14000, "2024-01-01"),
        track(5, "7A", 13600, "2025-01-01"),
        track(6, "8A", 12800, "2026-06-01"),
        track(7, "9A", 0, "2026-07-01"),
        track(8, "8A", 13900, "Unreleased-01-01"),
        track(9, "", 13800, "2026-08-01"),
    ])
}

fn ids(source: TrackSource, lib: &Library, by: &MatchSort) -> Vec<u64> {
    let spec = ViewSpec { source, sort: SortColumn::TrackNo, descending: false, query: String::new(), filter: Default::default() };
    let mut view = lib.open_view(&spec);
    lib.match_view(&mut view, by);
    view.rows.iter().map(|&row| lib.ids[row as usize]).collect()
}

#[test]
fn key_and_date_put_the_same_key_then_its_neighbours_newest_first() {
    let by = MatchSort { key: Some("8A".into()), reach: KeyReach::Related2, bpm_x100: None, dates: vec![MatchDate::Released] };
    // `Am` is 8A by its classic name; an unreleased track goes by the day it was added.
    assert_eq!(ids(TrackSource::Collection, &library(), &by), [6, 8, 4, 2, 7, 5, 1, 9, 3]);
}

#[test]
fn key_and_bpm_put_the_nearest_bpm_first_and_far_ones_after_every_near_one() {
    let by = MatchSort { key: Some("Am".into()), reach: KeyReach::Related2, bpm_x100: Some(13800), dates: vec![] };
    assert_eq!(ids(TrackSource::Collection, &library(), &by), [2, 8, 4, 1, 5, 6, 7, 3, 9]);
}

#[test]
fn all_three_put_the_newest_first_inside_each_group() {
    let by = MatchSort { key: Some("8A".into()), reach: KeyReach::Related2, bpm_x100: Some(13800), dates: vec![MatchDate::Released] };
    assert_eq!(ids(TrackSource::Collection, &library(), &by), [8, 4, 2, 5, 1, 6, 7, 9, 3]);
}

#[test]
fn bpm_and_date_leave_the_key_out() {
    let by = MatchSort { key: None, reach: KeyReach::Related2, bpm_x100: Some(13800), dates: vec![MatchDate::Released] };
    assert_eq!(ids(TrackSource::Collection, &library(), &by), [9, 3, 8, 5, 4, 1, 2, 7, 6]);
}

#[test]
fn a_playlist_keeps_its_own_track_numbers_and_repeats() {
    let mut lib = library();
    let playlist = add_playlist(&mut lib, "Set", &[2, 0, 1, 0]);
    let spec = ViewSpec { source: TrackSource::Playlist(playlist), sort: SortColumn::TrackNo, descending: false, query: String::new(), filter: Default::default() };
    let mut view = lib.open_view(&spec);
    lib.match_view(&mut view, &MatchSort { key: Some("8A".into()), reach: KeyReach::Related2, bpm_x100: None, dates: vec![MatchDate::Released] });
    let shown: Vec<(u64, u32)> = view.rows.iter().enumerate().map(|(at, &row)| (lib.ids[row as usize], view.track_no_at(at))).collect();
    assert_eq!(shown, [(2, 3), (1, 2), (1, 4), (3, 1)]);
}

#[test]
fn the_reach_is_the_traffic_lights() {
    let lib = library_from(&["2A", "2B", "1A", "3A", "1B", "3B", "4A", "12A", "12B"].iter().enumerate()
        .map(|(at, key)| track(at as u64 + 1, key, 13800, "")).collect::<Vec<_>>());
    let first = |key: &str, reach, count: usize| {
        let by = MatchSort { key: Some(key.into()), reach, bpm_x100: None, dates: vec![] };
        let mut found = ids(TrackSource::Collection, &lib, &by)[..count].to_vec();
        found.sort_unstable();
        found
    };
    assert_eq!(first("2A", KeyReach::Same, 1), [1]);
    assert_eq!(first("2A", KeyReach::Related1, 2), [1, 2]);
    assert_eq!(first("2A", KeyReach::Related2, 4), [1, 2, 3, 4]);
    assert_eq!(first("2A", KeyReach::Related3, 6), [1, 2, 3, 4, 5, 6]);
    // 12 is next to 1.
    assert_eq!(first("1A", KeyReach::Related3, 6), [1, 2, 3, 5, 8, 9]);
}

#[test]
fn a_comment_holding_the_release_date_is_read_as_one() {
    let lib = library_from(&[("2025-10-01", "2026-01-01"), ("2026-05-04", "2026-05-08"), ("Unreleased", "2026-03-01"), ("2026-05-04", "2026-06-01"), ("", "2026-02-01")]
        .iter().enumerate()
        .map(|(at, &(comment, added))| TestTrack { comment, date_added: added, ..track(at as u64 + 1, "8A", 13800, "") })
        .collect::<Vec<_>>());
    let by = |dates| MatchSort { key: Some("8A".into()), dates, ..MatchSort::default() };
    assert_eq!(ids(TrackSource::Collection, &lib, &by(vec![MatchDate::Comment])), [2, 4, 3, 5, 1]);
    // The second date settles what the first leaves equal.
    assert_eq!(ids(TrackSource::Collection, &lib, &by(vec![MatchDate::Comment, MatchDate::Added])), [4, 2, 3, 5, 1]);
    assert_eq!(ids(TrackSource::Collection, &lib, &by(vec![MatchDate::Added])), [4, 2, 3, 5, 1]);
}

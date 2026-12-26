//! The match order: a list put in the order its tracks mix with one track.
//!
//! Not one of rekordbox's sorts. The Key and BPM headings are combined with
//! each other or with a date heading, against the track on the player: the tracks
//! that go with it come first, and the order the headings were clicked in
//! decides among them. Nothing is left out of the list.

use std::cmp::Reverse;

use crate::key::camelot_rank;
use crate::view::View;
use crate::{Library, Row};

/// How far a BPM may be from the track's, in percent, to count as near: a
/// little pitch on each deck.
const NEAR_BPM_PERCENT: u64 = 3;

/// How far round the loaded track's key another still goes with it: the
/// Traffic Light's setting, so the keys it lights are the ones put first.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum KeyReach {
    /// `2A` for a track in 2A.
    Same,
    /// 2B too.
    Related1,
    /// 1A and 3A too.
    Related2,
    /// 1B and 3B too.
    #[default]
    Related3,
}

impl KeyReach {
    /// Whether a key goes with ours; both are places on the wheel.
    fn holds(self, ours: u32, theirs: u32) -> bool {
        let same_letter = ours & 1 == theirs & 1;
        // Steps between the two numbers, the short way round.
        let apart = (ours / 2).abs_diff(theirs / 2);
        match apart.min(12 - apart) {
            0 => same_letter || self != Self::Same,
            1 if same_letter => matches!(self, Self::Related2 | Self::Related3),
            1 => self == Self::Related3,
            _ => false,
        }
    }
}

/// A heading that holds a date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchDate {
    /// The comment, where many DJ tools and DJs write the release date.
    Comment,
    Released,
    Added,
}

/// One heading of a match order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchBy {
    /// The track's own key first, then the others that go with it.
    Key,
    /// The nearest BPM first.
    Bpm,
    /// The newest first.
    Date(MatchDate),
}

/// What to match, and against what.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MatchSort {
    /// The headings, the one that counts most first.
    pub by: Vec<MatchBy>,
    /// The key to go with, as a classic name or a Camelot code.
    pub key: String,
    pub reach: KeyReach,
    pub bpm_x100: u32,
}

/// A row's place under one heading; smaller goes first.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Place<'a> {
    Steps(u32),
    Date(Reverse<&'a str>),
}

impl Library {
    /// Reorders an opened view by [`MatchSort`]. Equal rows keep the order
    /// the view had, and a playlist's track numbers follow their rows.
    pub fn match_view(&self, view: &mut View, by: &MatchSort) {
        let key = camelot_rank(&by.key);
        // The position comes last and is unique, so equal rows stay in the
        // order the view had.
        let mut order: Vec<_> = view.rows.iter().copied().enumerate()
            .map(|(position, row)| (self.match_rank(row, key, by), position))
            .collect();
        order.sort_unstable();
        view.reorder(order.iter().map(|&(_, position)| position));
    }

    /// What mixes with the track goes first whatever the headings' order;
    /// that order then decides inside each group.
    fn match_rank(&self, row: Row, ours: u32, by: &MatchSort) -> (u8, Vec<Place<'_>>) {
        let at = row as usize;
        let theirs = self.key.get(at).map_or(u32::MAX, |&id| camelot_rank(self.keys.name(id)));
        let key_step = if ours == u32::MAX || theirs == u32::MAX {
            2
        } else if ours == theirs {
            0
        } else if by.reach.holds(ours, theirs) {
            1
        } else {
            2
        };
        let bpm = self.bpm_x100.get(at).copied().unwrap_or(0);
        let away = if bpm == 0 || by.bpm_x100 == 0 { u32::MAX } else { by.bpm_x100.abs_diff(bpm) };
        let near = u64::from(away) * 100 <= u64::from(by.bpm_x100) * NEAR_BPM_PERCENT;

        let with_key = by.by.contains(&MatchBy::Key);
        let with_bpm = by.by.contains(&MatchBy::Bpm);
        let group = if with_key && key_step == 2 {
            2
        } else if with_bpm && !near {
            // The right key too far away still beats a wrong key.
            if with_key { 1 } else { 2 }
        } else {
            0
        };
        let places = by.by.iter().map(|heading| match heading {
            MatchBy::Key => Place::Steps(key_step),
            // By the whole BPM: 127.99 and 128.00 are as near as each other,
            // and the next heading settles them.
            MatchBy::Bpm => Place::Steps(away.saturating_add(50) / 100),
            MatchBy::Date(date) => Place::Date(Reverse(self.match_date(at, *date))),
        })
        // Left equal by every heading, the exact BPM decides.
        .chain(with_bpm.then_some(Place::Steps(away)))
        .collect();
        (group, places)
    }

    /// A row's date under one of the date headings.
    fn match_date(&self, at: usize, date: MatchDate) -> &str {
        let (comment, released, added) = (self.comment.get(at), self.release_date.get(at), self.date_added.get(at));
        // DJs write `Unreleased` for a bootleg, which as text would sort
        // above every year: it goes by the day it was added.
        let text = match date {
            MatchDate::Comment if starts_with_year(comment) => comment,
            MatchDate::Comment | MatchDate::Released if starts_with_year(released) => released,
            MatchDate::Added | MatchDate::Comment | MatchDate::Released => added,
        };
        // The day alone, whatever follows it in the comment.
        text.get(..10).unwrap_or(text)
    }
}

fn starts_with_year(text: &str) -> bool {
    text.len() >= 4 && text.bytes().take(4).all(|b| b.is_ascii_digit())
}

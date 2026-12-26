//! The match order: a list put in the order its tracks mix with one track.
//!
//! Not one of rekordbox's sorts. The Key and BPM headings are combined with
//! each other or with a date heading, against the track on the player: the tracks
//! that go with it come first and, with the date among the headings, the
//! newest come first within each group. Nothing is left out of the list.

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

/// What to match, and against what. A field left `None` is not matched on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MatchSort {
    /// The key to go with, as a classic name or a Camelot code.
    pub key: Option<String>,
    pub reach: KeyReach,
    pub bpm_x100: Option<u32>,
    /// Newest first within a group, by the first date and then by the next.
    /// With none the nearest BPM is first.
    pub dates: Vec<MatchDate>,
}

impl Library {
    /// Reorders an opened view by [`MatchSort`]. Equal rows keep the order
    /// the view had, and a playlist's track numbers follow their rows.
    pub fn match_view(&self, view: &mut View, by: &MatchSort) {
        let key = by.key.as_deref().map(camelot_rank);
        let bpm = by.bpm_x100.filter(|&bpm| bpm > 0);
        let mut order: Vec<_> = view.rows.iter().copied().enumerate()
            .map(|(position, row)| (self.match_rank(row, key, bpm, by), position))
            .collect();
        // The position is unique, so an unstable sort still keeps equal rows
        // in the order the view had.
        order.sort_unstable();
        view.reorder(order.into_iter().map(|(_, position)| position));
    }

    /// Smaller goes first: the group, then the date, then how far the BPM is.
    fn match_rank(&self, row: Row, key: Option<u32>, bpm: Option<u32>, by: &MatchSort) -> (u8, Reverse<[&str; 2]>, u32) {
        let at = row as usize;
        let key_step = key.map_or(0, |ours| {
            let theirs = self.key.get(at).map_or(u32::MAX, |&id| camelot_rank(self.keys.name(id)));
            if ours == u32::MAX || theirs == u32::MAX {
                2
            } else if ours == theirs {
                0
            } else if by.reach.holds(ours, theirs) {
                1
            } else {
                2
            }
        });
        let theirs = self.bpm_x100.get(at).copied().unwrap_or(0);
        let away = bpm.map_or(0, |ours| if theirs == 0 { u32::MAX } else { ours.abs_diff(theirs) });
        let near = bpm.is_none_or(|ours| u64::from(away) * 100 <= u64::from(ours) * NEAR_BPM_PERCENT);
        // Same key and near, matching key and near, the same two further
        // away, then every other track.
        let group = match (key_step, near) {
            (2, _) => 4,
            (step, true) => step,
            // With no key asked for, a far BPM is simply the rest.
            (_, false) if key.is_none() => 4,
            (step, false) => step + 2,
        };
        let date = |place: usize| by.dates.get(place).map_or("", |&date| self.match_date(at, date));
        (group, Reverse([date(0), date(1)]), away)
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

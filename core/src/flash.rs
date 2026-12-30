//! Speed reading: which words show at once, for how long, and at which letter the eye rests. As Readest's `services/rsvp`.

use crate::reader::Flash;
use serde::{Deserialize, Serialize};
use std::{ops::Range, time::Duration};

pub const SPEED: u32 = 300;
pub const SPEEDS: std::ops::RangeInclusive<u32> = 100..=2000;
pub const STEP: u32 = 50;
pub const PAUSE: u32 = 100;
pub const PAUSES: [u32; 8] = [25, 50, 75, 100, 125, 150, 175, 200];
/// In px.
pub const SIZES: [f32; 10] = [20., 24., 30., 36., 48., 60., 68., 80., 96., 128.];
/// The first stands for the theme's own.
pub const COLORS: [&str; 6] = ["", "#EF4444", "#3B82F6", "#22C55E", "#F97316", "#A855F7"];
const WARM_UP: f32 = 4.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Flashing {
    /// Seconds before the first word, and before the next one after a rest: like the first, unless set.
    pub start_delay: u32,
    pub resume_delay: Option<u32>,
    pub at_once: usize,
    pub split_hyphens: bool,
    pub warm_up: bool,
    pub longer_for_long: bool,
    pub by_letter: bool,
    /// All of a word is colored, where it has no letters in a row.
    pub whole_word: bool,
    /// Which of `SIZES` and `COLORS`.
    pub size: usize,
    pub color: usize,
    pub no_context: bool,
    /// The words are marked on their page, not shown alone.
    pub in_page: bool,
}

impl Default for Flashing {
    fn default() -> Self {
        Self { start_delay: 3, resume_delay: None, at_once: 1, split_hyphens: false, warm_up: false, longer_for_long: false, by_letter: false, whole_word: false, size: 4, color: 0, no_context: false, in_page: false }
    }
}

fn unspaced(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{ac00}'..='\u{d7af}' | '\u{20000}'..='\u{2ceaf}')
}

/// Whether a text is in a script that has no spaces between its words.
pub fn is_unspaced(text: &str) -> bool {
    text.chars().any(unspaced)
}

pub fn is_right_to_left(text: &str) -> bool {
    text.chars().any(|c| matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}'))
}

/// A word's text before the letter to look at, that letter, and what is after it.
pub fn split(word: &str) -> (&str, &str, &str) {
    use unicode_segmentation::UnicodeSegmentation;
    let at = if is_unspaced(word) {
        let core = word.trim_end_matches(|c: char| !c.is_alphanumeric()).chars().count();
        core.max(1) / 2
    } else {
        match word.chars().filter(|c| c.is_alphanumeric() || *c == '_').count() {
            0..=3 => 0,
            4..=5 => 1,
            6..=8 => 2,
            _ => 3,
        }
    };
    let at = word.char_indices().nth(at).map_or(0, |c| c.0);
    let letter = word.grapheme_indices(true).rev().find(|g| g.0 <= at).unwrap_or((0, ""));
    let end = letter.0 + letter.1.len();
    (&word[..letter.0], letter.1, &word[end..])
}

/// A word in parts, after each hyphen or … that is between letters.
pub fn parts(word: &str) -> Vec<Range<usize>> {
    let (mut out, mut from) = (Vec::new(), 0);
    let letter = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphabetic());
    let mut cuts: Vec<(usize, usize)> = word.match_indices('-').chain(word.match_indices("...")).map(|(i, m)| (i, i + m.len())).collect();
    cuts.sort();
    if cuts.iter().any(|&(a, b)| letter(word[..a].chars().last()) && letter(word[b..].chars().next())) {
        for (_, end) in cuts {
            if letter(word[end..].chars().next()) {
                out.push(from..end);
                from = end;
            }
        }
    }
    out.push(from..word.len());
    out
}

/// Where the words end that are shown together with the one at `from`: before the next sentence or paragraph.
pub fn end(words: &[Flash], from: usize, at_once: usize) -> usize {
    let most = words.len().min(from + at_once.max(1));
    (from..most).find(|&i| ends(&words[i])).map_or(most, |i| i + 1)
}

/// Where those before `at` begin.
pub fn before(words: &[Flash], at: usize, at_once: usize) -> usize {
    if at == 0 || at_once == 1 {
        return at.saturating_sub(1);
    }
    let mut start = words[..at - 1].iter().rposition(ends).map_or(0, |i| i + 1);
    loop {
        let end = end(words, start, at_once);
        if end >= at {
            return start;
        }
        start = end;
    }
}

fn ends(word: &Flash) -> bool {
    let text = word.text.trim_end_matches([')', '"', '\'', '”', '’', '»']);
    word.ends || text.ends_with(['.', '!', '?', ';', '—', '–', '。', '！', '？', '；'])
}

/// How long a word shows, or a part of one: at so many words a minute, with a pause at signs, so long after it began to run.
pub fn lasts(text: &str, speed: u32, pause: u32, runs: f32, s: &Flashing) -> Duration {
    let mut ms = 60_000.0 / speed as f32;
    if s.warm_up {
        ms /= 0.7 + 0.3 * (runs / WARM_UP).min(1.0);
    }
    let length = text.encode_utf16().count();
    ms *= if is_unspaced(text) {
        match length { 0..=1 => 0.9, 2 => 1.0, 3 => 1.2, 4 => 1.3, _ => 1.4 }
    } else {
        match length { 0..=8 => 1.0, 9..=12 => 1.1, _ => 1.3 }
    };
    if s.longer_for_long {
        let digits = text.split(|c: char| !c.is_numeric()).any(|d| d.chars().count() >= 3);
        if digits || text.chars().filter(|c| c.is_alphanumeric()).count() >= 9 {
            ms += 60.0;
        }
    }
    if text.ends_with(['.', '!', '?', ',', ';', ':', '–', '—']) {
        ms += pause as f32;
    }
    Duration::from_secs_f32(ms / 1000.0)
}

/// `7m 48s`, for so many words.
pub fn left(words: usize, speed: u32) -> String {
    let minutes = words as f32 / speed as f32;
    if minutes < 1.0 {
        return format!("{}s", (minutes * 60.0).ceil());
    }
    let seconds = (minutes * 60.0).round() as u64;
    if seconds < 3600 {
        let (m, s) = (seconds / 60, seconds % 60);
        return if s > 0 { format!("{m}m {s}s") } else { format!("{m}m") };
    }
    let minutes = minutes.round() as u64;
    format!("{}h {}m", minutes / 60, minutes % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_show_as_readest_has_them() {
        assert_eq!(split("“reading,”"), ("“r", "e", "ading,”"));
        assert_eq!(split("a"), ("", "a", ""));
        assert_eq!(split("extraordinary"), ("ext", "r", "aordinary"));
        assert_eq!(split("東京に。"), ("東", "京", "に。"));
        let of = |w: &'static str| parts(w).into_iter().map(|r| &w[r]).collect::<Vec<_>>();
        assert_eq!(of("well-known...fact"), ["well-", "known...", "fact"]);
        assert_eq!(of("-5"), ["-5"]);

        let words: Vec<Flash> = "One two three. Four five six seven eight".split(' ').map(|w| Flash { text: w.into(), ends: w == "seven" }).collect();
        assert_eq!((end(&words, 0, 5), end(&words, 3, 2), end(&words, 5, 3)), (3, 5, 7));
        assert_eq!((before(&words, 7, 2), before(&words, 5, 2), before(&words, 3, 1)), (5, 3, 2));

        let ms = |text: &str, speed, pause, runs, s: &Flashing| (lasts(text, speed, pause, runs, s).as_secs_f32() * 1000.0).round();
        let s = Flashing::default();
        assert_eq!(ms("word", 300, 100, 0.0, &s), 200.0);
        assert_eq!(ms("end.", 300, 100, 0.0, &s), 300.0);
        let s = Flashing { warm_up: true, longer_for_long: true, ..s };
        assert_eq!(ms("1914", 300, 100, 4.0, &s), 260.0);
        assert_eq!(ms("word", 300, 100, 0.0, &s), 286.0);
        for (words, expected) in [(594, "1m 59s"), (599, "2m"), (17_999, "1h 0m"), (35_999, "2h 0m")] {
            assert_eq!(left(words, 300), expected);
        }
        assert_eq!((left(150, 300), left(2340, 300), left(36_000, 300)), ("30s".into(), "7m 48s".into(), "2h 0m".into()));
    }
}

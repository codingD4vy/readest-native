//! Read Aloud: a book's sentences, the voices that say them, and the thread that plays those. No UI
//! and no book in it, so that every app of ours can use it with its own voices and its own sound.

pub mod kept;
pub mod player;
mod sound;
pub mod text;

use std::{ops::Range, sync::{Arc, LazyLock}};

/// A word of a sentence, and when it is said: seconds from the sound's beginning.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub at: f32,
    pub text: String,
}

/// What a voice made of a sentence.
#[derive(Clone, Debug, Default)]
pub struct Said {
    pub mp3: Vec<u8>,
    /// None from a voice that doesn't tell.
    pub words: Vec<Word>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Trouble {
    /// This sentence can't be said; the next may.
    Skip,
    /// Later it may work.
    Offline(String),
    /// Nothing will, before the reader does something about it.
    Stop(String),
}

/// Says a text in a language with a voice. It may take its time: a thread of its own asks.
pub type Say = Arc<dyn Fn(&str, &str, &str) -> Result<Said, Trouble> + Send + Sync>;

#[derive(Debug, PartialEq)]
pub struct Voice {
    pub id: &'static str,
    pub lang: &'static str,
    /// Its language as one says it.
    pub language: &'static str,
    pub female: Option<bool>,
}

impl Voice {
    /// Its first name, and what else it is: `Multilingual`, `Expressive`.
    pub fn name(&self) -> (&'static str, Option<&'static str>) {
        let name = self.id.strip_prefix(self.lang).unwrap_or(self.id).trim_start_matches('-').trim_end_matches("Neural");
        ["Multilingual", "Expressive"].into_iter().find_map(|v| Some((name.strip_suffix(v)?, Some(v)))).unwrap_or((name, None))
    }
}

/// Readest's online voices, as it lists them.
pub static VOICES: LazyLock<Vec<Voice>> = LazyLock::new(|| {
    include_str!("../data/voices.txt").lines().filter_map(|l| {
        let mut words = l.splitn(4, ' ');
        let (id, lang, female) = (words.next()?, words.next()?, words.next()?);
        Some(Voice { id, lang, language: words.next()?, female: match female { "female" => Some(true), "male" => Some(false), _ => None } })
    }).collect()
});

fn base(lang: &str) -> &str {
    lang.split('-').next().unwrap_or(lang)
}

/// The English of the reader's system, for books that only say they are English.
fn english() -> &'static str {
    static LOCALE: LazyLock<String> = LazyLock::new(|| {
        let said = ["LC_ALL", "LANG"].iter().find_map(|v| std::env::var(v).ok().filter(|v| v.starts_with("en_")));
        said.and_then(|s| s.get(..5).map(|s| s.replace('_', "-"))).unwrap_or_else(|| "en-US".into())
    });
    &LOCALE
}

/// The voices for a language, in Readest's order: the book's region first, then the large ones.
pub fn voices(lang: &str) -> Vec<&'static Voice> {
    let lang = if lang == "en" { english() } else { lang };
    let region = |v: &Voice| {
        let region = v.lang.split('-').nth(1).unwrap_or("");
        ["CN", "TW", "HK", "US", "GB"].iter().position(|r| *r == region).unwrap_or(9)
    };
    let mut out: Vec<_> = VOICES.iter().filter(|v| base(v.lang) == base(lang)).collect();
    out.sort_by_key(|v| (!(lang.contains('-') && v.lang == lang), region(v), v.name().0));
    out
}

/// The voice for a language: the one chosen for it, or the first there is.
pub fn voice_for(lang: &str, chosen: Option<&str>) -> &'static str {
    let known = |id: &str| VOICES.iter().find(|v| v.id == id).map(|v| v.id);
    chosen.and_then(known).unwrap_or_else(|| match voices(lang).first().map(|v| v.id) {
        // A child's.
        None | Some("en-US-AnaNeural") => "en-US-AriaNeural",
        Some(id) => id,
    })
}

/// What a voice says of itself, in its language, for one who chooses.
pub fn sample(lang: &str) -> &'static str {
    let of = |code: &str| include_str!("../data/samples.txt").lines().find_map(|l| l.split_once('\t').filter(|l| l.0 == code)).map(|l| l.1);
    let traditional = ["zh-Hant", "zh-TW", "zh-HK", "zh-MO"].iter().any(|z| lang.starts_with(z));
    let code = if traditional { "zh-Hant" } else if base(lang) == "no" { "nb" } else { base(lang) };
    of(code).or_else(|| of("en")).unwrap_or_default()
}

/// How much it is read with, and how the pauses shrink with the speed (Readest's gap.ts).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pace {
    pub rate: f32,
    pub sentence_gap: f32,
    pub paragraph_gap: f32,
}

impl Pace {
    fn scaled(&self, gap: f32) -> f32 {
        (gap / self.rate.max(0.1).powf(0.6) * 100.0).round() / 100.0
    }

    /// The pause after a sentence: a question or a cry is left to land.
    fn after(&self, text: &str, last_of_block: bool) -> f32 {
        if last_of_block {
            return self.scaled(self.paragraph_gap);
        }
        let end = text.trim_end_matches(|c: char| c.is_whitespace() || "\"'”’»›)]}）」』》".contains(c));
        let strong = end.ends_with(['?', '!', '…', '‽', '？', '！']) || end.ends_with("...");
        self.scaled(self.sentence_gap) * if strong { 2.0 } else { 1.0 }
    }
}

/// Finds a voice's words in the text it was given, one after the other.
fn words_in(text: &str, words: &[Word]) -> Vec<Option<Range<usize>>> {
    let mut from = 0;
    words.iter().map(|w| {
        let word = w.text.trim();
        let at = from + text.get(from..)?.find(word).filter(|_| !word.is_empty())?;
        from = at + word.len();
        Some(at..from)
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voices_are_readests() {
        assert!(VOICES.len() > 300);
        assert_eq!(voice_for("en-US", None), "en-US-AriaNeural");
        assert_eq!(voices("en-GB")[0].lang, "en-GB");
        assert_eq!(voice_for("de", Some("de-DE-TanjaNeural")), "de-DE-TanjaNeural");
        assert_eq!(voice_for("xx", None), "en-US-AriaNeural");
        let v = VOICES.iter().find(|v| v.id == "en-AU-WilliamMultilingualNeural").unwrap();
        assert_eq!(v.name(), ("William", Some("Multilingual")));
    }

    #[test]
    fn pauses_shrink_with_the_speed_and_words_are_found() {
        let pace = Pace { rate: 2.0, sentence_gap: 0.15, paragraph_gap: 0.3 };
        assert_eq!((pace.after("Yes.", false), pace.after("“Yes!”", false), pace.after("Yes!", true)), (0.1, 0.2, 0.2));
        let words = ["the", "cat", "dog", "the"].map(|w| Word { at: 0.0, text: w.into() });
        assert_eq!(words_in("the cat, the hat", &words), [Some(0..3), Some(4..7), None, Some(9..12)]);
    }
}

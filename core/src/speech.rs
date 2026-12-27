//! Read Aloud: a book's sentences, the voices that say them, and the thread that plays those. No UI
//! and no book in it, so that every app of ours can use it with its own voices and its own sound.

pub mod kept;
pub mod narrated;
pub mod offline;
pub mod paired;
pub mod player;
pub mod roles;
pub mod served;
pub mod skips;
pub mod speakers;
pub(crate) mod sound;
mod spoken;
pub mod text;

use std::{ops::Range, sync::{Arc, LazyLock, RwLock}};

/// A word of a sentence, and when it is said: seconds from the sound's beginning.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub at: f32,
    pub text: String,
}

/// What a voice made of a sentence.
#[derive(Clone, Debug, Default)]
pub struct Said {
    /// MP3 or WAV.
    pub sound: Vec<u8>,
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
    /// The engine of the phone that has it, one of `ENGINES`, and its name there. None is one of Readest's online ones.
    pub own: Option<(&'static (&'static str, &'static str), &'static str)>,
    /// `own` is a service that the reader set up, by its id and name.
    pub served: bool,
}

impl Voice {
    /// Whether the phone itself has it.
    pub fn is_phones(&self) -> bool {
        self.own.is_some() && !self.served
    }

    /// Its first name, and what else it is: `Multilingual`, `Expressive`.
    pub fn name(&self) -> (&'static str, Option<&'static str>) {
        if let Some((_, name)) = self.own {
            return (name, None);
        }
        let name = self.id.strip_prefix(self.lang).unwrap_or(self.id).trim_start_matches('-').trim_end_matches("Neural");
        ["Multilingual", "Expressive"].into_iter().find_map(|v| Some((name.strip_suffix(v)?, Some(v)))).unwrap_or((name, None))
    }
}

/// Readest's online voices, as it lists them.
pub static VOICES: LazyLock<Vec<Voice>> = LazyLock::new(|| {
    include_str!("../data/voices.txt").lines().filter_map(|l| {
        let mut words = l.splitn(4, ' ');
        let (id, lang, female) = (words.next()?, words.next()?, words.next()?);
        Some(Voice { id, lang, language: words.next()?, female: match female { "female" => Some(true), "male" => Some(false), _ => None }, own: None, served: false })
    }).collect()
});

/// What Readest calls the engines of phones, by how the ids of their voices begin; any other is the first.
static ENGINES: [(&str, &str); 20] = [
    ("default", "System TTS"), ("aispeech", "Aispeech"), ("azure", "Azure TTS"), ("bdetts", "BDeTTS"), ("bdotts", "BDoTTS"), ("bytedance", "ByteDance TTS"), ("edgetts", "Edge TTS"),
    ("gemini", "Gemini TTS"), ("google", "Google TTS"), ("huoshan", "HuoShan TTS"), ("isstts", "IssTTS"), ("microsoft", "Microsoft TTS"), ("mstrans", "MSTrans TTS"), ("msctts", "Msc TTS"),
    ("peiyinya", "PeiYinYa TTS"), ("sougou", "Sougou TTS"), ("vcstts", "VcsTTS"), ("weread", "WeRead TTS"), ("xfpeiyin", "XFPeiYin"), ("xiaomi", "XiaoMi TTS"),
];

/// What the phone told of its own voices last, and those.
static OWN: RwLock<(String, &[Voice])> = RwLock::new((String::new(), &[]));

/// The phone's own voices, as it tells of them: for each a line with its id, its language, and what that is called.
pub fn set_own(told: String) {
    let mut own = OWN.write().unwrap_or_else(|e| e.into_inner());
    if own.0 == told {
        return;
    }
    // They are kept for good, as the online ones are: a phone's voices change once in a blue moon.
    let keep = |s: String| -> &'static str { s.leak() };
    let voices: Vec<_> = told.lines().filter_map(|l| {
        let mut words = l.splitn(3, '\t');
        let (id, lang, language) = (words.next()?, words.next()?.replace('_', "-"), words.next()?);
        let lang = match lang.split_once('-') {
            // Some engines have codes of their own for Chinese.
            Some(("chn" | "cmn", region)) => format!("zh-{region}"),
            None if matches!(&*lang, "chn" | "cmn") => "zh".into(),
            _ => lang,
        };
        let engine = ENGINES.iter().find(|e| id.split('_').next() == Some(e.0));
        let name = engine.map_or(id.to_owned(), |e| id.replacen(&format!("{}_", e.0), "", 1).replacen(&format!("{lang}-"), "", 1).replacen("Neural", "", 1).trim().to_owned());
        let name = keep(name.replacen("NOT_SET", "Default", 1));
        Some(Voice { id: keep(id.into()), lang: keep(lang), language: keep(language.into()), female: None, own: Some((engine.unwrap_or(&ENGINES[0]), name)), served: false })
    }).collect();
    *own = (told, voices.leak());
}

/// Every voice there is: those of the reader's services, Readest's online ones, then the phone's own.
pub fn all() -> impl Iterator<Item = &'static Voice> {
    served::all().iter().chain(VOICES.iter()).chain(OWN.read().unwrap_or_else(|e| e.into_inner()).1)
}

pub fn find(id: &str) -> Option<&'static Voice> {
    all().find(|v| v.id == id)
}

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

/// The voices for a language, in Readest's order: those of the reader's services, the online ones first, then each engine's; of those the book's region, then the large ones.
pub fn voices(lang: &str) -> Vec<&'static Voice> {
    let lang = if lang == "en" { english() } else { lang };
    let region = |v: &Voice| {
        let region = v.lang.split('-').nth(1).unwrap_or("");
        ["CN", "TW", "HK", "US", "GB"].iter().position(|r| *r == region).unwrap_or(9)
    };
    // A service's are in its own order.
    let (mut out, mut rest): (Vec<_>, Vec<_>) = all().filter(|v| base(v.lang) == base(lang) || v.lang == served::ANY).partition(|v| v.served);
    rest.sort_by_key(|v| (v.own.map(|o| (o.0.0 != "default", o.0.0)), !(lang.contains('-') && v.lang == lang), region(v), v.name().0));
    out.append(&mut rest);
    out
}

/// The voice for a language: the one chosen for it, or the first there is. While the `online` ones don't answer, only the phone's own are.
pub fn voice_for(lang: &str, chosen: Option<&str>, online: bool) -> &'static str {
    let here = |v: &&Voice| online || v.is_phones();
    // One of a service is only used if it is chosen.
    chosen.and_then(find).filter(here).map(|v| v.id).unwrap_or_else(|| match voices(lang).into_iter().filter(|v| !v.served).find(here).map(|v| v.id) {
        // A child's.
        None | Some("en-US-AnaNeural") => "en-US-AriaNeural",
        Some(id) => id,
    })
}

/// Without the readings that are in brackets after a word: of a Han sign in Han or kana, of a Hangul one in Han (Readest's
/// stripInlineReadingAnnotations).
pub fn without_readings(text: &str) -> String {
    const HAN: &str = r"\p{Unified_Ideograph}\u{3005}\u{3006}\u{3007}\u{303b}\u{f900}-\u{faff}";
    static INLINE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        let enclosed = |signs: &str| format!(r"(?:（[{signs}]+）|\([{signs}]+\)|《[{signs}]+》)");
        let kana = r"ぁ-ゖ゛-ゟァ-ヿ";
        regex::Regex::new(&format!(r"([{HAN}]){}|(\p{{Hangul}}){}", enclosed(&format!("{HAN}{kana}")), enclosed(HAN))).expect("a good pattern")
    });
    INLINE.replace_all(text, "$1$2").into_owned()
}

#[test]
fn readings_in_brackets_are_left_out() {
    assert_eq!(without_readings("漢字（かんじ）を読《よ》む（笑い）"), "漢字を読む（笑い）");
    assert_eq!(without_readings("한자(漢字) 그리고 (漢字)"), "한자 그리고 (漢字)");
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
pub mod tests {
    use super::*;

    /// One at a time: which voices there are is the same for all.
    pub static ALONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn voices_are_readests() {
        let _alone = crate::library::lock(&ALONE);
        assert!(VOICES.len() > 300);
        assert_eq!(voice_for("en-US", None, true), "en-US-AriaNeural");
        assert_eq!(voices("en-GB")[0].lang, "en-GB");
        assert_eq!(voice_for("de", Some("de-DE-TanjaNeural"), true), "de-DE-TanjaNeural");
        assert_eq!(voice_for("xx", None, true), "en-US-AriaNeural");
        let v = VOICES.iter().find(|v| v.id == "en-AU-WilliamMultilingualNeural").unwrap();
        assert_eq!(v.name(), ("William", Some("Multilingual")));
    }

    #[test]
    fn a_phone_has_voices_too() {
        let _alone = crate::library::lock(&ALONE);
        set_own("en-gb-x-rjs-local\ten-GB\tEnglish (United Kingdom)\nen-US\ten-US\tEnglish (United States)\ngoogle_en-US-NovaNeural\ten_US\tEnglish (United States)\ncmn_a\tcmn-CN\tChinese (China)\n".into());
        let own = |lang| voices(lang).into_iter().filter_map(|v| Some((v.own?.0.1, v.name().0))).collect::<Vec<_>>();
        assert_eq!(own("en-GB"), [("System TTS", "en-gb-x-rjs-local"), ("System TTS", "en-US"), ("Google TTS", "Nova")]);
        assert_eq!(own("zh"), [("System TTS", "cmn_a")]);
        assert!(voices("en-GB")[0].own.is_none());
        assert_eq!((voice_for("en-GB", None, false), voice_for("en", Some("en-US"), true)), ("en-gb-x-rjs-local", "en-US"));
        // Where it has none for a language, an online one is asked, and says what is wrong.
        assert_eq!(voice_for("ja", None, false), "en-US-AriaNeural");
    }

    #[test]
    fn pauses_shrink_with_the_speed_and_words_are_found() {
        let pace = Pace { rate: 2.0, sentence_gap: 0.15, paragraph_gap: 0.3 };
        assert_eq!((pace.after("Yes.", false), pace.after("“Yes!”", false), pace.after("Yes!", true)), (0.1, 0.2, 0.2));
        let words = ["the", "cat", "dog", "the"].map(|w| Word { at: 0.0, text: w.into() });
        assert_eq!(words_in("the cat, the hat", &words), [Some(0..3), Some(4..7), None, Some(9..12)]);
    }
}

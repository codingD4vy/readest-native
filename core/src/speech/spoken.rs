//! What a voice is given where it would misread the text as it is printed: letters whose marks are signs of their own,
//! and what the rules of a language spell out. After Readest's `services/tts/spokenText`.

use super::Word;
use fancy_regex::Regex;
use std::{ops::Range, sync::LazyLock};
use unicode_normalization::UnicodeNormalization;

/// What precedes a span, and the span; and what is said for it, given the text after it and all of it.
type Rule = (Regex, Box<dyn Fn(&str, &str, &str) -> Option<String> + Send + Sync>);

struct Edit {
    at: Range<usize>,
    text: String,
}

/// Text to say, and which spans of it stand for which of the source.
pub struct Spoken {
    pub text: String,
    spans: Vec<(Range<usize>, Range<usize>)>,
}

impl Spoken {
    fn new(source: &str, edits: Vec<Edit>) -> Self {
        let (mut text, mut from, mut spans) = (String::new(), 0, Vec::new());
        for edit in edits {
            text += &source[from..edit.at.start];
            let start = text.len();
            text += &edit.text;
            from = edit.at.end;
            spans.push((start..text.len(), edit.at));
        }
        text += &source[from..];
        Self { text, spans }
    }

    /// Where a place is in the source: within an edit, its near side.
    fn back(&self, place: usize, is_end: bool) -> usize {
        let mut shift = 0;
        for (here, there) in &self.spans {
            if place < here.start || is_end && place == here.start {
                break;
            }
            if place < here.end {
                return if is_end { there.end } else { there.start };
            }
            shift = there.end as isize - here.end as isize;
        }
        (place as isize + shift) as usize
    }

    /// The words the voice tells of, as the source writes them. Several for one there are one.
    fn words(&self, source: &str, words: Vec<Word>) -> Vec<Word> {
        let (mut out, mut from, mut last): (Vec<Word>, usize, usize) = (Vec::new(), 0, 0);
        for word in words {
            let said = word.text.trim();
            let Some(at) = self.text[from..].find(said).filter(|_| !said.is_empty()).map(|at| from + at) else {
                out.push(word);
                continue;
            };
            from = at + said.len();
            let (start, end) = (self.back(at, false), self.back(from, true));
            if start < last {
                continue;
            }
            last = end;
            out.push(Word { text: source.get(start..end).unwrap_or(said).to_owned(), ..word });
        }
        out
    }
}

/// Has it said, and the words told of as they are in the text.
pub fn say(say: &super::Say, text: &str, lang: &str, voice: &str) -> Result<super::Said, super::Trouble> {
    let whole = composed(text);
    let inner = whole.as_ref().map_or(text, |w| &w.text);
    let spelled = spelled(inner, lang);
    let mut said = say(spelled.as_ref().map_or(inner, |s| &s.text), lang, voice)?;
    for (of, source) in [(&spelled, inner), (&whole, text)] {
        if let Some(of) = of {
            said.words = of.words(source, said.words);
        }
    }
    Ok(said)
}

/// Letters whose marks come after them, as in EPUBs made on macOS, are noise to some voices.
fn composed(text: &str) -> Option<Spoken> {
    static APART: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\p{L}\p{M}+|[\x{1100}-\x{1112}][\x{1161}-\x{1175}][\x{11A8}-\x{11C2}]?").unwrap());
    let edits: Vec<Edit> = APART.find_iter(text).filter_map(|m| {
        let one: String = m.as_str().nfc().collect();
        // Not shorter: letters that are taken apart (Hindi ड़), or whose marks only change places.
        (one.chars().count() < m.as_str().chars().count()).then(|| Edit { at: m.range(), text: one })
    }).collect();
    (!edits.is_empty()).then(|| Spoken::new(text, edits))
}

fn spelled(text: &str, lang: &str) -> Option<Spoken> {
    // To cover another language, its rules go here. Where two of them meet, the first one counts.
    let rules: &[Rule] = match lang.split(['-', '_']).next()? {
        "ro" | "ron" | "rum" => &ROMANIAN,
        _ => return None,
    };
    static ENDS: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r#"^[\s\p{Pe}\p{Pf}”"]*$"#).unwrap());
    let mut edits: Vec<Edit> = Vec::new();
    for (pattern, spell) in rules {
        for found in pattern.captures_iter(text).flatten() {
            let Some(span) = found.get(2) else { continue };
            let rest = &text[span.end()..];
            let Some(mut to) = spell(span.as_str(), rest, text).filter(|to| to != span.as_str()) else { continue };
            if span.as_str().ends_with('.') {
                // The dot of an abbreviation can also be the one that ends the sentence; or it is printed without a space.
                if ENDS.is_match(rest) {
                    to.push('.');
                } else if rest.starts_with(char::is_alphanumeric) {
                    to.push(' ');
                }
            }
            if !edits.iter().any(|e| span.start() < e.at.end && e.at.start < span.end()) {
                edits.push(Edit { at: span.range(), text: to });
            }
        }
    }
    edits.sort_by_key(|e| e.at.start);
    (!edits.is_empty()).then(|| Spoken::new(text, edits))
}

/// The start of a word.
const BEFORE: &str = r"(?:^|[^\p{L}\p{N}.-])";

fn capital(word: &str) -> String {
    let mut letters = word.chars();
    letters.next().map(|c| c.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

fn capital_like(word: &str, source: &str) -> String {
    if source.starts_with(char::is_uppercase) { capital(word) } else { word.to_owned() }
}

/// Spells out these where `next` follows. They match as listed or capitalized, never in capitals, with or without a space after
/// a dot inside them.
fn abbreviations(words: &'static [(&'static str, &'static str)], next: &str) -> Rule {
    let key = |word: &str| {
        let mut out = String::new();
        for c in word.chars() {
            if !(c.is_whitespace() && out.ends_with(['.', ' '])) {
                out.push(if c.is_whitespace() { ' ' } else { c });
            }
        }
        out
    };
    let mut patterns: Vec<String> = words.iter().map(|w| key(w.0)).collect();
    patterns.sort_by_key(|w| std::cmp::Reverse(w.chars().count()));
    let patterns: Vec<String> = patterns.iter().map(|word| {
        let first = word.chars().next().unwrap();
        let rest = &word[first.len_utf8()..];
        let mut out = format!("[{first}{}]", first.to_uppercase());
        for (i, c) in rest.char_indices() {
            match c {
                '.' if i + 1 < rest.len() => out += r"\.\s*",
                '.' => out += r"\.",
                ' ' => out += r"\s+",
                c => out.push(c),
            }
        }
        out
    }).collect();
    let pattern = Regex::new(&format!("({BEFORE})({}){next}", patterns.join("|"))).unwrap();
    (pattern, Box::new(move |span, _, _| {
        let span_key = key(span);
        let mut letters = span_key.chars();
        let small: String = letters.next().map(|c| c.to_lowercase().chain(letters).collect()).unwrap_or_default();
        let found = |k: &str| words.iter().find(|w| key(w.0) == k).map(|w| w.1);
        Some(capital_like(found(&span_key).or(found(&small))?, span))
    }))
}

const TO_99: &str = "(?:XC|XL|L?X{0,3})(?:IX|IV|V?I{0,3})";

fn number(roman: &str) -> u32 {
    let of = |c: char| match c { 'I' => 1, 'V' => 5, 'X' => 10, 'L' => 50, 'C' => 100, 'D' => 500, 'M' => 1000, _ => 0 };
    let digits: Vec<u32> = roman.chars().map(of).collect();
    digits.iter().enumerate().fold(0i64, |sum, (i, &d)| if digits.get(i + 1).is_some_and(|&n| d < n) { sum - i64::from(d) } else { sum + i64::from(d) }) as u32
}

const MONTHS: [&str; 12] = ["ianuarie", "februarie", "martie", "aprilie", "mai", "iunie", "iulie", "august", "septembrie", "octombrie", "noiembrie", "decembrie"];

fn matches(pattern: &str, text: &str) -> bool {
    Regex::new(pattern).unwrap().is_match(text).unwrap_or(false)
}

/// Romanian voices don't know most abbreviations.
static ROMANIAN: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    let roman = format!("M{{0,3}}(?:CM|CD|D?C{{0,3}}){TO_99}");
    let rule = |pattern: String, spell: Box<dyn Fn(&str, &str, &str) -> Option<String> + Send + Sync>| (Regex::new(&pattern).unwrap(), spell);
    // Without a dot, dl is also a decilitre; lt. is also litres.
    let name = r"(?=\s*(?:\p{Lu}|(?:dr|prof|conf|lect|ing|arh|av|col|lt)\.))";
    // col. is also co-authors, or a column: col. IV.
    let no_numeral = format!(r"(?!\s*(?=[IVXLCDM]{{2}}){roman}(?!\p{{L}}))");
    vec![
        // A chapter's heading that is only a numeral. A lone letter may be a drop cap, and past 99 they are words, too (CD, MIX).
        rule(format!(r"^(\s*)(?=[IVXLC]{{2}}|[IVX]\.)({TO_99})(?=\.?\s*$)"), Box::new(|s, _, _| Some(number(s).to_string()))),
        rule(
            format!(r"(?i)({BEFORE}(?:(?:cap|vol)\.\s*|(?:(?:sub)?capitolul|volumul|partea|cartea|actul|scena|tomul|anul)\s+))(?=[IVX]|[LCDM][IVXLCDM])({roman})(?![\p{{L}}\p{{N}}-])"),
            Box::new(|s, _, _| (s == s.to_uppercase()).then(|| if s == "I" { "întâi".into() } else { number(s).to_string() })),
        ),
        abbreviations(&[("sec.", "secolul")], r"(?=\s*[IVX]+(?![\p{L}\p{N}]))"),
        rule(format!(r"({BEFORE})([Ss]f\.)(?=\s*\p{{Lu}})"), Box::new(|word, rest, _| {
            let name: String = rest.trim_start().chars().take_while(|c| c.is_alphabetic()).collect();
            if matches(r"(?i)^(?:Apostoli|Arhangheli|Împăra[țţ]i|Mucenici|Părin[țţ]i|Trei)$", &name) {
                return Some(capital_like("sfinții", word));
            }
            let female = matches(r"(?i)^(?:Treime|Cruce|Liturghie|Vineri|Evanghelie|Carte|Împărt[ăa][șş]anie)$|[aă]$", &name)
                && !matches(r"(?i)^(?:Toma|Luca|Mina|Sava|Nichita|Zaharia|Ilia|Anania|Iona|Varnava)$", &name);
            Some(capital_like(if female { "sfânta" } else { "sfântul" }, word))
        })),
        rule(format!(r"({BEFORE})([0-9]{{1,2}}\.(?:0?[1-9]|1[0-2])\.[0-9]{{4}})(?!\.?\p{{N}})"), Box::new(|date, _, _| {
            let parts: Vec<u32> = date.split('.').filter_map(|p| p.parse().ok()).collect();
            Some(format!("{} {} {}", parts[0], MONTHS[parts[1] as usize - 1], parts[2]))
        })),
        // Read out only before a number: "cap", "art" and "sc" also end sentences.
        abbreviations(
            &[("nr.", "numărul"), ("pag.", "pagina"), ("pg.", "pagina"), ("p.", "pagina"), ("pp.", "paginile"), ("cap.", "capitolul"), ("vol.", "volumul"), ("fig.", "figura"),
              ("art.", "articolul"), ("alin.", "alineatul"), ("bl.", "blocul"), ("sc.", "scara"), ("et.", "etajul"), ("ap.", "apartamentul")],
            r"(?=\s*(?:[0-9]|(?:[IVXL]|[IVXLCDM]{2,})(?!\p{L}|-\p{Ll})))",
        ),
        abbreviations(&[("alin.", "alineatul")], r"(?=\s*\([0-9])"),
        abbreviations(&[("lit.", "litera")], r"(?=\s*\p{Ll}\))"),
        abbreviations(&[("dl", "domnul"), ("dna", "doamna"), ("lt.", "locotenent"), ("jud.", "județul"), ("com.", "comuna")], name),
        abbreviations(&[("col.", "colonel")], &format!("{no_numeral}{name}")),
        // A street can start with a number: str. 1 Decembrie.
        abbreviations(&[("str.", "strada"), ("bd.", "bulevardul"), ("b-dul", "bulevardul"), ("șos.", "șoseaua"), ("şos.", "șoseaua")], r"(?=\s*(?:[0-9]+\s+)?\p{Lu})"),
        abbreviations(
            &[("dl.", "domnul"), ("d-l", "domnul"), ("d-lui", "domnului"), ("dna.", "doamna"), ("d-ra", "domnișoara"), ("d-voastră", "dumneavoastră"), ("dv.", "dumneavoastră"), ("dra.", "domnișoara"),
              ("dr.", "doctor"), ("prof.", "profesor"), ("prof. univ.", "profesor universitar"), ("conf. univ.", "conferențiar universitar"), ("lect. univ.", "lector universitar"), ("ing.", "inginer"),
              ("arh.", "arhitect"), ("av.", "avocat"), ("gh.", "Gheorghe"), ("șt.", "Ștefan"), ("şt.", "Ștefan"), ("etc.", "etcetera"), ("ș.a.", "și altele"), ("ş.a.", "și altele"),
              ("ș.a.m.d.", "și așa mai departe"), ("ş.a.m.d.", "și așa mai departe"), ("î.Hr.", "înainte de Hristos"), ("î.hr.", "înainte de Hristos"), ("d.Hr.", "după Hristos"), ("d.hr.", "după Hristos"),
              ("î.e.n.", "înaintea erei noastre"), ("e.n.", "era noastră"), ("cca.", "circa"), ("aprox.", "aproximativ"), ("de ex.", "de exemplu"), ("nr. crt.", "numărul curent")],
            r"(?=\p{Lu}|[^\p{L}\p{N}-]|$)",
        ),
        rule(r"()(\p{L}+)".into(), Box::new(|word, _, source| {
            // Books made with fonts from before Unicode have ª º þ Þ for Ș ș ț Ț. In text with the right letters a Þ is Icelandic.
            static OLD: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)[þÞ]|[ªº]\p{L}|[aeiouãâî]º").unwrap());
            static NEW: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new("(?i)[ășțşţ]").unwrap());
            if !word.contains(['î', 'Î', 'ª', 'º', 'þ', 'Þ', 'ã', 'Ã']) {
                return None;
            }
            Some(modern(word, OLD.is_match(source) && !NEW.is_match(source)))
        })),
    ]
});

/// The spelling before 1993: cînd, pîine, sînt.
fn modern(word: &str, old_font: bool) -> String {
    let word: String = if old_font { word.chars().map(|c| match c { 'ª' => 'Ș', 'º' => 'ș', 'þ' => 'ț', 'Þ' => 'Ț', 'ã' => 'ă', 'Ã' => 'Ă', c => c }).collect() } else { word.to_owned() };
    if matches("(?i)^s[îÎ]nt(?:em|e[țţ]i)?$", &word) {
        return word.replacen('î', "u", 1).replacen('Î', "u", 1);
    }
    // An î after a vowel or one of these starts a word of its own: neîntrerupt, subînțeles.
    if matches("(?i)^(?:sub|des|dez|super|din)î", &word) {
        return word;
    }
    let letters: Vec<char> = word.chars().collect();
    let consonant = |c: char| "bcdfghjklmnprsșştțţvxz".contains(c.to_lowercase().next().unwrap_or(c));
    (0..letters.len()).map(|i| match letters[i] {
        c @ ('î' | 'Î') if i > 0 && consonant(letters[i - 1]) && i + 1 < letters.len() => if c == 'î' { 'â' } else { 'Â' },
        c => c,
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> String {
        spelled(text, "ro-RO").map_or(text.to_owned(), |s| s.text)
    }

    #[test]
    fn romanian_is_spelled_out() {
        // Of Readest's own tests, spokenText.test.ts.
        for (printed, said) in [
            ("dl. Popescu", "domnul Popescu"), ("Dl.Popescu", "Domnul Popescu"), ("cap. XII", "capitolul 12"), ("XII", "12"), ("Capitolul I", "Capitolul întâi"),
            ("sf. Maria", "sfânta Maria"), ("Sf. Nicolae", "Sfântul Nicolae"), ("la 24.01.1859", "la 24 ianuarie 1859"), ("nr.5", "numărul 5"),
            ("mere, pere etc.", "mere, pere etcetera."), ("cînd sînt", "când sunt"), ("neîntrerupt", "neîntrerupt"), ("DNA", "DNA"), ("str. 1 Decembrie", "strada 1 Decembrie"),
            ("prof. univ. dr. Ion", "profesor universitar doctor Ion"), ("un cap.", "un cap."), ("sec. XX", "secolul XX"),
        ] {
            assert_eq!(read(printed), said, "{printed}");
        }
        assert!(spelled("Dr. Who", "en").is_none());
    }

    #[test]
    fn words_are_told_as_they_are_printed() {
        let source = "Pe dl. Pop s\u{326}i altii";
        let voice: super::super::Say = std::sync::Arc::new(|text, _, _| {
            assert_eq!(text, "Pe domnul Pop și altii");
            Ok(super::super::Said { sound: Vec::new(), words: text.split(' ').enumerate().map(|(i, w)| Word { at: i as f32, text: w.into() }).collect() })
        });
        let said = say(&voice, source, "ro", "x").unwrap();
        assert_eq!(said.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>(), ["Pe", "dl.", "Pop", "s\u{326}i", "altii"]);
    }
}

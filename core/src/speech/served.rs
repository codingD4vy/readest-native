//! Voices of speech services with a key of the reader's own (Readest's custom TTS services): OpenAI's and all that speak as it
//! does, Xiaomi MiMo, Fish Audio and ElevenLabs. They are asked straight from this device.

use super::{Said, Trouble, Voice, Word};
use crate::{library::lock, web};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, fs, path::PathBuf, sync::{LazyLock, Mutex, RwLock}, time::Duration};
use unicode_segmentation::UnicodeSegmentation;

/// The language of a voice that speaks them all.
pub const ANY: &str = "mul";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Service {
    pub id: String,
    /// What it goes by on every device: its id.
    pub content_id: String,
    pub name: String,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    /// How it is to speak, for models that listen to that.
    pub instructions: String,
    /// `mp3`, `wav`, or `none` for what it does by itself. Empty is MP3.
    pub response_format: String,
    /// Names of voices with commas between, for a service that has no list of them.
    pub voices: String,
    pub disabled: bool,
    pub added_at: u64,
    pub updated_at: u64,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

/// A voice as its service has it: the name it is asked for by, its language, and what is shown of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Listed {
    name: String,
    lang: Option<String>,
    label: Option<String>,
}

fn listed(name: &str, lang: Option<&str>, label: Option<&str>) -> Listed {
    Listed { name: name.into(), lang: lang.map(Into::into), label: label.map(Into::into) }
}

#[derive(Clone, Copy, PartialEq)]
enum Of {
    OpenAi,
    Mimo,
    Fish,
    ElevenLabs,
}

const OPENAI: [&str; 11] = ["alloy", "ash", "ballad", "coral", "echo", "fable", "nova", "onyx", "sage", "shimmer", "verse"];

impl Service {
    fn of(&self) -> Of {
        let host = url::Url::parse(self.base_url.trim()).ok().and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_default();
        let on = |domain: &str| host == domain || host.ends_with(&format!(".{domain}"));
        if on("xiaomimimo.com") { Of::Mimo } else if on("fish.audio") { Of::Fish } else if on("elevenlabs.io") { Of::ElevenLabs } else { Of::OpenAi }
    }

    /// Whether it takes instructions, and a format.
    pub fn takes(&self) -> (bool, bool) {
        (matches!(self.of(), Of::OpenAi | Of::Mimo), self.of() == Of::OpenAi)
    }

    fn at(&self, path: &str) -> String {
        // An address with the end of it on works, too.
        let base = self.base_url.trim().trim_end_matches('/');
        let base = base.strip_suffix("/audio/speech").or(base.strip_suffix("/audio/voices")).unwrap_or(base);
        format!("{}{path}", base.trim_end_matches('/'))
    }

    fn root(&self) -> String {
        url::Url::parse(self.base_url.trim()).map(|u| u.origin().ascii_serialization()).unwrap_or_default()
    }

    /// Where it is asked to speak.
    pub fn endpoint(&self, voice: &str) -> String {
        match self.of() {
            Of::Mimo => self.root() + "/v1/chat/completions",
            Of::Fish => self.root() + "/v1/tts/stream/with-timestamp",
            Of::ElevenLabs => format!("{}/v1/text-to-speech/{voice}/with-timestamps", self.root()),
            Of::OpenAi => self.at("/audio/speech"),
        }
    }

    fn signs(&self) -> Option<(&'static str, String)> {
        (!self.api_key.is_empty()).then(|| match self.of() {
            Of::ElevenLabs => ("xi-api-key", self.api_key.clone()),
            _ => ("Authorization", format!("Bearer {}", self.api_key)),
        })
    }

    fn standard(&self) -> Vec<Listed> {
        match self.of() {
            Of::ElevenLabs => [
                ("EXAVITQu4vr4xnSDxMaL", "Sarah - Mature, Reassuring, Confident"), ("JBFqnCBsd6RMkjVDRZzb", "George - Warm, Captivating Storyteller"),
                ("Xb7hH8MSUJpSbSDYk0k2", "Alice - Clear, Engaging Educator"), ("nPczCjzI2devNBz1zQrb", "Brian - Deep, Resonant and Comforting"),
            ].map(|(name, label)| listed(name, None, Some(label))).to_vec(),
            _ => OPENAI.map(|v| listed(v, None, None)).to_vec(),
        }
    }

    /// The voices it has where that needs no asking.
    fn known(&self) -> Option<Vec<Listed>> {
        let typed: Vec<_> = self.voices.split(',').map(str::trim).filter(|v| !v.is_empty()).map(|v| listed(v, None, None)).collect();
        match self.of() {
            _ if !typed.is_empty() => Some(typed),
            Of::Mimo => Some(["冰糖", "茉莉", "苏打", "白桦"].map(|v| listed(v, Some("zh-CN"), None)).into_iter().chain(["Mia", "Chloe", "Milo", "Dean"].map(|v| listed(v, Some("en-US"), None))).collect()),
            Of::Fish => Some([
                ("933563129e564b19a115bedd57b7406a", "Sarah"), ("bf322df2096a46f18c579d0baa36f41d", "Adrian"),
                ("536d3a5e000945adb7038665781a4aca", "Ethan"), ("b347db033a6549378b48d00acb0d06cd", "Selene"),
            ].map(|(name, label)| listed(name, None, Some(label))).to_vec()),
            _ => None,
        }
    }

    /// Those it lists. None if it didn't answer: then what they are isn't known.
    fn list(&self) -> Option<Vec<Listed>> {
        let at = if self.of() == Of::ElevenLabs { self.root() + "/v1/voices" } else { self.at("/audio/voices") };
        let mut ask = web::agent(false).get(at).config().timeout_global(Some(Duration::from_secs(5))).build();
        if let Some((name, value)) = self.signs() {
            ask = ask.header(name, value);
        }
        let mut answer = ask.call().ok()?;
        match answer.status().as_u16() {
            200..300 => {}
            404 | 405 => return Some(self.standard()),
            _ => return None,
        }
        let found = parsed(&answer.body_mut().read_json().ok()?);
        Some(if found.is_empty() { self.standard() } else { found })
    }

    /// What tells what it made from what it would make now.
    fn scope(&self) -> String {
        format!("{}\n{}\n{}\n{}", self.base_url, self.model, self.instructions, self.response_format)
    }

    fn say(&self, text: &str, voice: &str) -> Result<Said, Trouble> {
        let offline = |e: String| Trouble::Offline(format!("{}: {e}", self.name));
        let of = self.of();
        let plain = matches!(of, Of::Fish | Of::ElevenLabs).then(|| unmarked(text));
        let text = plain.as_deref().unwrap_or(text);
        let mut ask = web::agent(false).post(self.endpoint(&web::encoded(voice)));
        if let Some((name, value)) = self.signs() {
            ask = ask.header(name, value);
        }
        let body = match of {
            Of::Fish => {
                ask = ask.header("model", self.model.strip_prefix("fish-audio/").unwrap_or(&self.model));
                json!({ "text": text, "reference_id": voice, "format": "mp3" })
            }
            Of::ElevenLabs => json!({ "text": text, "model_id": self.model }),
            Of::Mimo => {
                let how = (!self.instructions.is_empty()).then(|| json!({ "role": "user", "content": self.instructions }));
                json!({ "model": self.model, "messages": how.into_iter().chain([json!({ "role": "assistant", "content": text })]).collect::<Vec<_>>(), "audio": { "format": "mp3", "voice": voice } })
            }
            Of::OpenAi => {
                let mut body = json!({ "model": self.model, "input": text, "voice": voice });
                if self.response_format != "none" {
                    body["response_format"] = if self.response_format.is_empty() { "mp3" } else { &*self.response_format }.into();
                }
                if !self.instructions.is_empty() {
                    body["instructions"] = self.instructions.clone().into();
                }
                body
            }
        };
        let mut answer = ask.send_json(body).map_err(|e| offline(e.to_string()))?;
        let status = answer.status().as_u16();
        let sound = answer.body_mut().with_config().limit(64 << 20).read_to_vec().map_err(|e| offline(e.to_string()))?;
        if !(200..300).contains(&status) {
            let why: String = String::from_utf8_lossy(&sound).chars().take(300).collect();
            let why = format!("{}: HTTP {status}{}{why}", self.name, if why.is_empty() { "" } else { " " });
            return Err(match status {
                // No later sentence will get past these; the others are about this one, or pass.
                401 | 403 | 404 => Trouble::Stop(why),
                408 | 409 | 425 | 429 | 500.. => Trouble::Offline(why),
                _ => Trouble::Skip,
            });
        }
        let none = || offline("no audio".into());
        match of {
            Of::OpenAi => Ok(Said { sound: unwrapped(sound), words: Vec::new() }),
            Of::Mimo => {
                let said: Value = serde_json::from_slice(&sound).map_err(|_| none())?;
                let sound = said["choices"][0]["message"]["audio"]["data"].as_str().and_then(|d| B64.decode(d).ok()).filter(|s| !s.is_empty()).ok_or_else(none)?;
                Ok(Said { sound, words: Vec::new() })
            }
            Of::Fish => fish(&String::from_utf8_lossy(&sound), text).ok_or_else(none),
            Of::ElevenLabs => eleven(&serde_json::from_slice(&sound).map_err(|_| none())?).ok_or_else(none),
        }
    }

    /// Lists its voices, and has the first say something: how many there are, and that.
    pub fn test(&self, text: &str) -> Result<(usize, Said), String> {
        let voices = self.known().or_else(|| self.list()).unwrap_or_else(|| self.standard());
        match self.say(text, &voices[0].name) {
            Ok(said) => Ok((voices.len(), said)),
            // With the address, so that a wrong one is easy to see.
            Err(Trouble::Stop(e) | Trouble::Offline(e)) => Err(format!("{e}\n{}", self.endpoint("{voice_id}"))),
            Err(Trouble::Skip) => Err(format!("HTTP 400\n{}", self.endpoint("{voice_id}"))),
        }
    }
}

/// `{ voices: [...] }`, of names or of objects with an id, a name and a language.
fn parsed(body: &Value) -> Vec<Listed> {
    body["voices"].as_array().into_iter().flatten().filter_map(|v| {
        if let Some(name) = v.as_str() {
            return Some(listed(name, None, None));
        }
        let said = |key: &str| v[key].as_str().map(str::trim).filter(|s| !s.is_empty());
        let name = ["id", "voice_id", "name"].iter().find_map(|k| v[*k].as_str())?;
        Some(listed(name, said("lang").or(said("language")), said("name")))
    }).collect()
}

/// These two take brackets for directions and angle brackets for markup; in a book both are text.
fn unmarked(text: &str) -> String {
    static MARKUP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<(/?)(\p{L}[\p{L}\p{M}\p{N}_.'’/:&-]*?[!?]*(?:\s+[\p{L}\p{N}][^\s<>]*?)?)\s*/?>").expect("a pattern"));
    // `x<y-z>w` is what it is.
    static SMALL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\p{L}[-/][\p{L}\p{N}]$").expect("a pattern"));
    let text = text.replace(['[', ']'], " ");
    MARKUP.replace_all(&text, |c: &regex::Captures| if SMALL.is_match(&c[2]) || c[2].contains(":/") || c[2].contains("&&") { c[0].to_owned() } else { format!(" {} ", &c[2]) }).into_owned()
}

/// Its events have a piece of the sound each, and the words of the part that belongs to, as far as it got: the last of those counts.
fn fish(said: &str, text: &str) -> Option<Said> {
    let (mut sound, mut parts) = (Vec::new(), BTreeMap::new());
    for event in said.lines().filter_map(|l| serde_json::from_str::<Value>(l.strip_prefix("data:")?.trim()).ok()) {
        sound.extend(event["audio_base64"].as_str().and_then(|a| B64.decode(a).ok()).unwrap_or_default());
        if let Some(words) = event["alignment"]["segments"].as_array() {
            let from = event["chunk_audio_offset_sec"].as_f64().unwrap_or(0.0);
            let words: Vec<_> = words.iter().filter_map(|w| Some((from + w["start"].as_f64()?, w["text"].as_str()?.to_owned()))).collect();
            parts.insert(event["chunk_seq"].as_u64().unwrap_or(0), words);
        }
    }
    // It writes ’ as ', so each is found in what was sent, and spelled as there.
    let straight = |text: &str| text.replace(['‘', '’', 'ʼ'], "'");
    let letters: Vec<char> = text.chars().collect();
    let sent: Vec<char> = letters.iter().map(|c| if matches!(c, '‘' | '’' | 'ʼ') { '\'' } else { *c }).collect();
    let mut from = 0;
    let words = parts.into_values().flatten().map(|(at, word)| {
        let sought: Vec<char> = straight(&word).chars().collect();
        let found = (!sought.is_empty()).then(|| sent[from..].windows(sought.len()).position(|w| *w == *sought)).flatten().map(|p| from + p);
        let text = found.map_or(word, |p| { from = p + sought.len(); letters[p..from].iter().collect() });
        Word { at: at as f32, text }
    }).collect();
    (!sound.is_empty()).then_some(Said { sound, words })
}

/// The whole sound, and when each letter begins.
fn eleven(said: &Value) -> Option<Said> {
    let sound = B64.decode(said["audio_base64"].as_str()?).ok().filter(|s| !s.is_empty())?;
    let times = &said["alignment"];
    let (mut text, mut starts) = (String::new(), Vec::new());
    for (letter, at) in times["characters"].as_array().into_iter().flatten().zip(times["character_start_times_seconds"].as_array().into_iter().flatten()) {
        starts.push((text.len(), at.as_f64().unwrap_or(0.0) as f32));
        text += letter.as_str().unwrap_or_default();
    }
    let words = text.unicode_word_indices().map(|(i, word)| Word { at: starts[starts.partition_point(|s| s.0 <= i) - 1].1, text: word.to_owned() }).collect();
    Some(Said { sound, words })
}

/// Some gateways take a whole WAV for bare sound and wrap it in another: the one inside is the voice's own.
fn unwrapped(sound: Vec<u8>) -> Vec<u8> {
    let is_wav = |b: &[u8]| b.len() >= 12 && b.starts_with(b"RIFF") && &b[8..12] == b"WAVE";
    let long = |b: &[u8]| u32::from_le_bytes(b[..4].try_into().expect("four")) as usize;
    let mut at = 12;
    while is_wav(&sound) && at + 8 <= sound.len() {
        let (size, start) = (long(&sound[at + 4..]), at + 8);
        if &sound[at..at + 4] == b"data" {
            let inner = &sound[start..(start + size).min(sound.len())];
            if is_wav(inner) {
                return inner[..(8 + long(&inner[4..])).min(inner.len())].to_vec();
            }
            break;
        }
        at = start + size + (size & 1);
    }
    sound
}

/// The services that can be asked, and their voices.
static SERVICES: RwLock<Vec<Service>> = RwLock::new(Vec::new());
static VOICES: RwLock<&[Voice]> = RwLock::new(&[]);
/// What each listed last on this device, by its id and address, and where that is kept: so its voices are there before it answers, or
/// if it doesn't.
static LISTS: Mutex<(Option<PathBuf>, BTreeMap<String, Vec<Listed>>)> = Mutex::new((None, BTreeMap::new()));

pub(super) fn all() -> &'static [Voice] {
    *VOICES.read().unwrap_or_else(|e| e.into_inner())
}

fn key(s: &Service) -> String {
    format!("{} {}", s.id, s.base_url)
}

/// Where the lists are kept.
pub fn keep_in(file: PathBuf) {
    let mut lists = lock(&LISTS);
    lists.1 = fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    lists.0 = Some(file);
}

/// Has these services, and the voices that are known of them. Whether a service is among them that never listed any.
pub fn set(services: Vec<Service>) -> bool {
    let services: Vec<Service> = services.into_iter().filter(|s| !s.disabled && !s.base_url.is_empty()).collect();
    let keep = |s: &str| -> &'static str { s.to_owned().leak() };
    let (mut voices, mut unknown) = (Vec::new(), false);
    let lists = lock(&LISTS);
    for s in &services {
        let there = s.known().or_else(|| lists.1.get(&key(s)).cloned());
        unknown |= there.is_none();
        let of = there.unwrap_or_else(|| s.standard());
        for v in of {
            // Kokoro's names begin with a letter for the language and one for who speaks: `zf_xiaobei`.
            let kokoro = v.name.as_bytes().first_chunk::<3>().filter(|b| b[2] == b'_' && matches!(b[1], b'f' | b'm')).map(|b| (b[0], b[1] == b'f'));
            let lang = kokoro.and_then(|k| Some(match k.0 { b'a' => "en-US", b'b' => "en-GB", b'e' => "es-ES", b'f' => "fr-FR", b'h' => "hi-IN", b'i' => "it-IT", b'j' => "ja-JP", b'p' => "pt-BR", b'z' => "zh-CN", _ => return None }));
            let lang = v.lang.as_deref().or(lang).unwrap_or(ANY);
            let language = super::VOICES.iter().find(|o| o.lang == lang).map_or(if lang == ANY { "Multilingual" } else { lang }, |o| o.language);
            let id = format!("{}:{}", s.id, v.name);
            voices.push((id, lang.to_owned(), language.to_owned(), kokoro.map(|k| k.1), s.name.clone(), s.id.clone(), v.label.unwrap_or(v.name)));
        }
    }
    drop(lists);
    let old = all();
    let same = old.len() == voices.len() && old.iter().zip(&voices).all(|(o, v)| o.id == v.0 && o.lang == v.1 && o.own.is_some_and(|w| w.0.1 == v.4 && w.1 == v.6));
    if !same {
        // For good, as the others: these change once in a while.
        let voices: Vec<Voice> = voices.into_iter().map(|(id, lang, language, female, service, of, name)| {
            let engine: &'static (&'static str, &'static str) = Box::leak(Box::new((keep(&of), keep(&service))));
            Voice { id: keep(&id), lang: keep(&lang), language: keep(&language), female, own: Some((engine, keep(&name))), served: true }
        }).collect();
        *VOICES.write().unwrap_or_else(|e| e.into_inner()) = voices.leak();
    }
    *SERVICES.write().unwrap_or_else(|e| e.into_inner()) = services;
    unknown
}

/// Asks those that have a list for it.
pub fn ask() {
    let services = SERVICES.read().unwrap_or_else(|e| e.into_inner()).clone();
    let found: Vec<_> = services.iter().filter(|s| s.known().is_none()).filter_map(|s| Some((key(s), s.list()?))).collect();
    if !found.is_empty() {
        let mut lists = lock(&LISTS);
        lists.1.extend(found);
        if let (Some(file), Ok(all)) = (&lists.0, serde_json::to_vec(&lists.1)) {
            let _ = file.parent().map(fs::create_dir_all).transpose().and_then(|_| fs::write(file, all));
        }
    }
    set(services);
}

fn service(voice: &str) -> Option<(Service, &str)> {
    let (id, voice) = voice.split_once(':')?;
    SERVICES.read().unwrap_or_else(|e| e.into_inner()).iter().find(|s| s.id == id).map(|s| (s.clone(), voice))
}

/// Says it, if the voice is one of these.
pub fn say(text: &str, voice: &str) -> Option<Result<Said, Trouble>> {
    service(voice).map(|(s, voice)| s.say(text, voice))
}

/// What else tells what this voice says: nothing for others.
pub(super) fn scope(voice: &str) -> String {
    service(voice).map(|s| s.0.scope()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn services_say_their_words() {
        let part = |b: &[u8]| B64.encode(b);
        let events = format!(
            "data: {}\n\ndata: {}\n",
            json!({ "audio_base64": part(b"ab"), "chunk_seq": 0, "alignment": { "segments": [{ "text": "I", "start": 0.1, "end": 0.2 }] } }),
            json!({ "audio_base64": part(b"c"), "chunk_seq": 0, "chunk_audio_offset_sec": 1.0, "alignment": { "segments": [{ "text": "I", "start": 0.1, "end": 0.2 }, { "text": "can't", "start": 0.5, "end": 0.9 }] } }),
        );
        let said = fish(&events, "I can’t").unwrap();
        assert_eq!((&*said.sound, said.words), (&b"abc"[..], vec![Word { at: 1.1, text: "I".into() }, Word { at: 1.5, text: "can’t".into() }]));
        let said = eleven(&json!({ "audio_base64": part(b"x"), "alignment": { "characters": ["H", "i", " ", "y", "o", "u"], "character_start_times_seconds": [0.0, 0.1, 0.2, 0.3, 0.4, 0.5] } })).unwrap();
        assert_eq!(said.words, [Word { at: 0.0, text: "Hi".into() }, Word { at: 0.3, text: "you".into() }]);
        assert_eq!(["[whispers] so <break/> it", "x<y, then z>w", "x<y-z>w", "a </b> c"].map(unmarked), [" whispers  so  break  it", "x<y, then z>w", "x<y-z>w", "a  b  c"]);
        let wav = |inside: &[u8]| [b"RIFF", &(inside.len() as u32 + 12).to_le_bytes()[..], b"WAVEdata", &(inside.len() as u32).to_le_bytes(), inside].concat();
        let inner = wav(b"1234");
        assert_eq!((unwrapped(wav(&[&inner[..], b"junk"].concat())), unwrapped(inner.clone())), (inner.clone(), inner));
    }

    #[test]
    fn services_have_voices() {
        let _alone = lock(&crate::speech::tests::ALONE);
        let s = |id: &str, base_url: &str, voices: &str| Service { id: id.into(), name: format!("My {id}"), base_url: base_url.into(), voices: voices.into(), ..Service::default() };
        let served = s("k", "http://127.0.0.1:1/v1/audio/speech/", "zf_xiaobei, nova");
        assert_eq!((served.endpoint(""), served.takes()), ("http://127.0.0.1:1/v1/audio/speech".into(), (true, true)));
        assert!(!set(vec![served, s("f", "https://api.fish.audio/v1", "")]));
        let v = super::super::find("k:zf_xiaobei").unwrap();
        assert_eq!((v.lang, v.female, v.name().0, v.own.unwrap().0.1), ("zh-CN", Some(true), "zf_xiaobei", "My k"));
        // They speak every language, and come first, but are only used if they are chosen.
        assert_eq!(super::super::voices("de").iter().take(2).map(|v| v.name().0).collect::<Vec<_>>(), ["nova", "Sarah"]);
        assert_eq!((super::super::voice_for("de", None, true), super::super::voice_for("de", Some("k:nova"), true)), ("de-DE-ChristophNeural", "k:nova"));
        assert!(set(vec![s("o", "https://api.openai.com/v1", "")]) && all().len() == 11);
        set(Vec::new());
        assert_eq!(parsed(&json!({ "voices": ["a", { "voice_id": "x", "name": " Eve " }, { "id": "b", "language": "fr" }, 3] })), [listed("a", None, None), listed("x", None, Some("Eve")), listed("b", Some("fr"), None)]);
    }
}

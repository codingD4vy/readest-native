//! AI services, and DeepL, with a key of the reader's own (Readest's custom translators). They are asked straight from this
//! device, with nothing of Readest's between.

use crate::{library::Settings, shared::md5, speech, translate, web};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{collections::HashSet, sync::Mutex, thread, time::Duration};

pub const DEEPL: &str = "deepl";
pub const OPENAI: &str = "openai-compatible";
/// The one that comes with an account, by Readest's name for it.
pub const CLOUD: &str = "readest-cloud";
/// Before the id of a service that translates.
pub const OWN: &str = "custom:";

/// So much goes with one request to an AI, and so many are asked at once.
const ITEMS: usize = 4;
const CHARS: usize = 3000;
const AT_ONCE: usize = 4;

pub const PROMPT: &str = "You are a professional literary translator translating a book from {{sourceLang}} into {{targetLang}}.
Book: {{bookTitle}} by {{bookAuthor}}
Translate faithfully and naturally, preserving the tone, style and meaning of the original. Keep names and terminology consistent.";
const ALONE: &str = "Output only the translation of the user's text, without explanations, notes or quotation marks.";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Service {
    pub id: String,
    /// What it goes by on every device: its id.
    pub content_id: String,
    /// `OPENAI` for anything that speaks as OpenAI does, `DEEPL`, or what only an iPhone has.
    #[serde(rename = "type")]
    pub kind: String,
    pub name: String,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub temperature: Option<f64>,
    /// `off`: it is asked not to think first.
    pub thinking: String,
    pub disabled: bool,
    pub added_at: u64,
    pub updated_at: u64,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

/// What an AI is told before it translates.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Prompt {
    pub id: String,
    pub content_id: String,
    pub name: String,
    pub system_prompt: String,
    pub added_at: u64,
    pub updated_at: u64,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

/// The book that is translated.
#[derive(Clone, Debug, Default)]
pub struct About {
    pub title: String,
    pub author: String,
}

/// A new id, as Readest makes them.
pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Requests that a model refused a field of: it isn't sent again.
static REFUSED: Mutex<Option<HashSet<String>>> = Mutex::new(None);

impl Service {
    fn host(&self) -> String {
        url::Url::parse(&self.base_url).ok().and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_default()
    }

    /// What asks a model not to think, as its host wants to be asked.
    fn no_thinking(&self) -> (&'static str, Value) {
        let host = self.host();
        let on = |all: &[&str]| all.iter().any(|d| host == *d || host.ends_with(&format!(".{d}")));
        if on(&["openrouter.ai"]) {
            ("reasoning", json!({ "effort": "none" }))
        } else if on(&["deepseek.com", "bigmodel.cn", "z.ai", "volces.com"]) {
            ("thinking", json!({ "type": "disabled" }))
        } else if on(&["siliconflow.cn", "siliconflow.com", "aliyuncs.com"]) {
            ("enable_thinking", false.into())
        } else {
            ("reasoning_effort", "none".into())
        }
    }

    fn base(&self) -> &str {
        self.base_url.trim().trim_end_matches('/')
    }

    /// What it answers, without what it thought.
    pub fn chat(&self, system: &str, user: &str, most: Option<u64>) -> Result<String, String> {
        self.asked(system, user, most, false)
    }

    /// The same in JSON, without thinking first, and with more time: a server at home may take minutes.
    pub fn chat_json(&self, system: &str, user: &str, most: Option<u64>) -> Result<String, String> {
        Self { thinking: "off".into(), ..self.clone() }.asked(system, user, most, true)
    }

    fn asked(&self, system: &str, user: &str, most: Option<u64>, json: bool) -> Result<String, String> {
        let key = format!("{}\n{}", self.base_url, self.model);
        let json_key = format!("json\n{key}");
        let refused = || REFUSED.lock().unwrap_or_else(|e| e.into_inner());
        let mut quiet = self.thinking == "off" && !refused().as_ref().is_some_and(|r| r.contains(&key));
        let mut as_json = json && !refused().as_ref().is_some_and(|r| r.contains(&json_key));
        let mut tries = 0;
        loop {
            let mut body = json!({ "model": self.model, "messages": [{ "role": "system", "content": system }, { "role": "user", "content": user }] });
            if let Some(warmth) = self.temperature {
                body["temperature"] = warmth.into();
            }
            if let Some(most) = most.filter(|m| *m > 0) {
                body["max_tokens"] = most.into();
            }
            if quiet {
                let (field, value) = self.no_thinking();
                body[field] = value;
            }
            if as_json {
                body["response_format"] = json!({ "type": "json_object" });
            }
            let mut ask = web::agent(false).post(format!("{}/chat/completions", self.base()));
            if json {
                ask = ask.config().timeout_recv_response(Some(Duration::from_secs(300))).build();
            }
            if !self.api_key.is_empty() {
                ask = ask.header("Authorization", format!("Bearer {}", self.api_key));
            }
            let (status, said) = match ask.send_json(body) {
                Ok(mut answer) => (answer.status().as_u16(), answer.body_mut().read_to_string().unwrap_or_default()),
                Err(e) => (0, e.to_string()),
            };
            let reply: Value = serde_json::from_str(&said).unwrap_or_default();
            match status {
                200..300 => {
                    let text = reply["choices"][0]["message"]["content"].as_str().ok_or("The AI provider returned an invalid reply.")?;
                    let text = text.trim_start();
                    return Ok(text.strip_prefix("<think>").and_then(|t| t.split_once("</think>")).map_or(text, |t| t.1).trim().to_owned());
                }
                400 if quiet => {
                    quiet = false;
                    refused().get_or_insert_default().insert(key.clone());
                }
                400 if as_json => {
                    as_json = false;
                    refused().get_or_insert_default().insert(json_key.clone());
                }
                // Busy, or not there: twice more.
                0 | 408 | 409 | 429 | 500.. if tries < if json { 1 } else { 2 } => {
                    tries += 1;
                    thread::sleep(Duration::from_secs(1 << tries));
                }
                _ => {
                    let why = reply["error"]["message"].as_str().or(reply["error"].as_str()).unwrap_or(&said).trim();
                    return Err(match status {
                        0 => why.to_owned(),
                        _ if why.is_empty() => format!("HTTP {status}"),
                        _ => why.chars().take(300).collect(),
                    });
                }
            }
        }
    }

    /// The models it has.
    pub fn models(&self) -> Result<Vec<String>, String> {
        let mut answer = web::agent(false).get(format!("{}/models", self.base())).header("Authorization", format!("Bearer {}", self.api_key)).call().map_err(|e| e.to_string())?;
        if !answer.status().is_success() {
            return Err(format!("Failed to fetch models: {}", answer.status().as_u16()));
        }
        let all: Value = answer.body_mut().read_json().map_err(|e| e.to_string())?;
        Ok(all["data"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str().map(str::to_owned)).collect())
    }

    /// These texts in another language. `prompt` is for an AI.
    pub fn translate(&self, texts: &[String], from: &str, to: &str, prompt: &str, about: &About) -> Result<Vec<String>, String> {
        if self.kind == DEEPL {
            return self.deepl(texts, from, to);
        }
        let system = filled(prompt, from, to, about);
        let mut batches: Vec<Vec<usize>> = Vec::new();
        for (i, text) in texts.iter().enumerate().filter(|t| !t.1.trim().is_empty()) {
            let fits = |b: &Vec<usize>| b.len() < ITEMS && b.iter().map(|&i| texts[i].chars().count()).sum::<usize>() + text.chars().count() <= CHARS;
            match batches.last_mut().filter(|b| fits(b)) {
                Some(batch) => batch.push(i),
                None => batches.push(vec![i]),
            }
        }
        let mut out = texts.to_vec();
        for some in batches.chunks(AT_ONCE) {
            let said: Vec<_> = thread::scope(|s| {
                let asked: Vec<_> = some.iter().map(|b| s.spawn(|| self.batch(&system, &b.iter().map(|&i| &*texts[i]).collect::<Vec<_>>()))).collect();
                asked.into_iter().map(|a| a.join().unwrap_or_else(|_| Err("failed".into()))).collect()
            });
            for (batch, said) in some.iter().zip(said) {
                batch.iter().zip(said?).for_each(|(&i, t)| out[i] = t);
            }
        }
        Ok(out)
    }

    fn batch(&self, system: &str, texts: &[&str]) -> Result<Vec<String>, String> {
        let n = texts.len();
        if n > 1 {
            let rules = format!(
                "The user's text contains {n} numbered blocks, each starting with a marker line like [n]. \
                Translate every block and output exactly {n} blocks in the same order, each starting with its original [n] marker line. \
                Output only the translations, without explanations or notes."
            );
            let asked: Vec<String> = texts.iter().enumerate().map(|(i, t)| format!("[{}]\n{t}", i + 1)).collect();
            if let Some(said) = numbered(&self.chat(&format!("{system}\n\n{rules}"), &asked.join("\n\n"), None)?, n) {
                return Ok(said);
            }
        }
        // Alone, or it put some together.
        texts.iter().map(|t| self.chat(&format!("{system}\n\n{ALONE}"), t, None)).collect()
    }

    fn deepl(&self, texts: &[String], from: &str, to: &str) -> Result<Vec<String>, String> {
        // The keys that cost nothing are for a server of their own.
        let server = if self.api_key.ends_with(":fx") { "api-free" } else { "api" };
        let asked: Vec<usize> = (0..texts.len()).filter(|&i| !texts[i].trim().is_empty()).collect();
        if asked.is_empty() {
            return Ok(texts.to_vec());
        }
        let mut body = json!({ "text": asked.iter().map(|&i| &texts[i]).collect::<Vec<_>>(), "target_lang": translate::deepl(to) });
        if !from.is_empty() && from != "AUTO" {
            body["source_lang"] = translate::deepl(from).into();
        }
        let send = || web::agent(false).post(format!("https://{server}.deepl.com/v2/translate")).header("Authorization", format!("DeepL-Auth-Key {}", self.api_key)).send_json(&body).map_err(|e| e.to_string());
        let mut answer = send()?;
        if answer.status() == 429 {
            let wait = answer.headers().get("Retry-After").and_then(|h| h.to_str().ok()?.parse().ok()).filter(|s| *s > 0).unwrap_or(2);
            thread::sleep(Duration::from_secs(wait.min(10)));
            answer = send()?;
        }
        match answer.status().as_u16() {
            200..300 => {}
            401 | 403 => return Err("Unauthorized".into()),
            456 => return Err(format!("DeepL quota exceeded for {}", self.name)),
            status => return Err(format!("Translation failed with status {status}")),
        }
        let said: Value = answer.body_mut().read_json().map_err(|e| e.to_string())?;
        let mut out = texts.to_vec();
        for (k, i) in asked.into_iter().enumerate() {
            if let Some(text) = said["translations"][k]["text"].as_str() {
                out[i] = text.to_owned();
            }
        }
        Ok(out)
    }
}

/// The blocks of `[1]\n…\n\n[2]\n…`, if it is those and no others.
fn numbered(text: &str, n: usize) -> Option<Vec<String>> {
    let mut blocks: Vec<String> = Vec::new();
    for line in text.lines() {
        // Some go on in the line of the number.
        let mark = line.trim_start().strip_prefix('[').and_then(|l| l.split_once(']')).and_then(|(k, rest)| Some((k.parse::<usize>().ok()?, rest)));
        match mark {
            Some((k, rest)) if k == blocks.len() + 1 => blocks.push(rest.trim().to_owned()),
            Some(_) => return None,
            None => if let Some(block) = blocks.last_mut() { *block += "\n"; *block += line },
        }
    }
    (blocks.len() == n).then(|| blocks.into_iter().map(|b| b.trim().to_owned()).collect())
}

/// A prompt with what it leaves open.
fn filled(prompt: &str, from: &str, to: &str, about: &About) -> String {
    let named = |lang: &str| {
        if lang.is_empty() || lang.eq_ignore_ascii_case("auto") {
            return "the source language".to_owned();
        }
        match &*translate::deepl(lang) {
            "ZH-Hans" => "Simplified Chinese".into(),
            "ZH-Hant" => "Traditional Chinese".into(),
            base => {
                let voice = speech::VOICES.iter().find(|v| v.lang.split('-').next().is_some_and(|l| l.eq_ignore_ascii_case(base)));
                voice.map_or(lang.to_owned(), |v| v.language.split(" (").next().unwrap_or(lang).to_owned())
            }
        }
    };
    [("sourceLang", named(from)), ("targetLang", named(to)), ("bookTitle", about.title.clone()), ("bookAuthor", about.author.clone())]
        .iter().fold(prompt.to_owned(), |text, (name, value)| text.replace(&format!("{{{{{name}}}}}"), value))
}

impl Settings {
    /// The service of the reader's own that this names, if it is one that translates.
    pub fn translator(&self, provider: &str) -> Option<&Service> {
        let id = provider.strip_prefix(OWN)?;
        self.custom_translators.iter().find(|s| s.id == id && !s.disabled && (s.kind == DEEPL || s.kind == OPENAI))
    }

    /// Their AI services that can be asked.
    pub fn ais(&self) -> impl Iterator<Item = &Service> {
        self.custom_translators.iter().filter(|s| s.kind == OPENAI && !s.disabled)
    }

    /// What an AI is told, by the reader's choice.
    pub fn prompt(&self) -> &str {
        self.translation_prompts.iter().find(|p| p.id == self.translation_prompt_id).map_or(PROMPT, |p| &p.system_prompt)
    }

    /// Where what a book's paragraphs say in the other language is kept: each service and prompt has its own.
    pub fn translated_in(&self) -> String {
        match self.translator(&self.translation_provider) {
            Some(s) if s.kind == DEEPL => format!("{}-{}", self.translation_target_lang, md5(&s.id)),
            Some(s) => format!("{}-{}", self.translation_target_lang, md5(&format!("{}\n{}\n{}", s.id, s.model, self.prompt()))),
            None => self.translation_target_lang.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::{Read, Write}, net::TcpListener};

    /// A service that answers each request with the next of these, and tells what it was asked.
    fn server(answers: Vec<(u16, String)>) -> (String, thread::JoinHandle<Vec<Value>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}/v1/", listener.local_addr().unwrap());
        (at, thread::spawn(move || answers.into_iter().map(|(status, answer)| {
            let (mut stream, _) = listener.accept().unwrap();
            let (mut said, mut some) = (Vec::new(), [0; 4096]);
            loop {
                let n = stream.read(&mut some).unwrap();
                said.extend(&some[..n]);
                let text = String::from_utf8_lossy(&said).into_owned();
                let Some((head, body)) = text.split_once("\r\n\r\n") else { continue };
                let long = head.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length: ").and_then(|n| n.parse::<usize>().ok())).unwrap_or(0);
                if body.len() >= long {
                    write!(stream, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{answer}", answer.len()).unwrap();
                    return serde_json::from_str(body).unwrap_or_default();
                }
            }
        }).collect()))
    }

    #[test]
    fn an_ai_translates_in_numbered_blocks() {
        let says = |text: &str| json!({ "choices": [{ "message": { "content": text } }] }).to_string();
        let (base_url, asked) = server(vec![(400, "{}".into()), (200, says("<think>hm</think>\n[1]\nEins\n\n[2] Zwei")), (200, says("Drei"))]);
        let ai = Service { kind: OPENAI.into(), base_url, model: "m".into(), thinking: "off".into(), temperature: Some(0.5), ..Service::default() };
        let texts = ["One", " ", "Two"].map(str::to_owned);
        let about = About { title: "T".into(), author: "A".into() };
        assert_eq!(ai.translate(&texts, "AUTO", "de", PROMPT, &about).unwrap(), ["Eins", " ", "Zwei"]);
        assert_eq!(ai.translate(&["Three".into()], "en", "zh-TW", PROMPT, &about).unwrap(), ["Drei"]);
        let asked = asked.join().unwrap();
        assert_eq!((&asked[0]["reasoning_effort"], &asked[1]["reasoning_effort"], &asked[2]["reasoning_effort"]), (&json!("none"), &Value::Null, &Value::Null));
        assert_eq!((asked[1]["messages"][1]["content"].as_str().unwrap(), &asked[1]["temperature"]), ("[1]\nOne\n\n[2]\nTwo", &json!(0.5)));
        let system = |i: usize| asked[i]["messages"][0]["content"].as_str().unwrap().to_owned();
        assert!(system(1).contains("from the source language into German") && system(2).contains("from English into Traditional Chinese") && system(2).contains("T by A"), "{}", system(2));
        assert_eq!((numbered("[1]\na\n[3]\nb", 2), numbered("a", 1)), (None, None));
        let id = new_id();
        assert_eq!((id.len(), id.split('-').count()), (36, 5));
    }
}

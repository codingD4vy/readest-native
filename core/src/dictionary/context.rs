//! What words mean where they stand, asked of Readest's own AI, which comes with an account, or of a service of the reader's own.
//! After Readest's contextDictionary.ts.

use super::{Entry, no_files};
use crate::{
    Result,
    cloud::Cloud,
    sheet::{escape, markdown},
};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Mutex};

/// What was explained since the app was started: it isn't paid for twice.
static KEPT: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

const PROMPT: &str = r#"You are a contextual dictionary inside an ebook reader. The reader selected a word or phrase in a book written in {{sourceLang}} and wants to know what it means in this passage.

Use the surrounding passage to pick the sense intended here, not just the most common one. Ground the entry only in the provided passage and do not invent facts about the book.
Write grammar, definition, explanation, example explanations and synonym nuances in {{targetLang}}. Keep the headword, example sentences and synonyms in the language of the book. Write pronunciation as IPA.
If the selection is a whole sentence or longer, explain what it means in context and leave pronunciation, grammar, examples and synonyms empty.
If a field is uncertain, leave it empty rather than guessing.

Return only valid JSON with this shape:
{
  "headword": "the selected text in its dictionary form",
  "pronunciation": "/IPA/",
  "grammar": "part of speech or usage pattern",
  "definition": "concise meaning in this context",
  "explanation": "how the selected text works in this passage",
  "examples": [{"sentence": "another example sentence", "explanation": "what the example shows"}],
  "synonyms": [{"phrase": "an alternative word or phrase", "nuance": "how it differs here"}]
}
Give at most 2 examples and at most 3 synonyms."#;

/// Words, and what is around them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Passage {
    pub text: String,
    pub before: String,
    pub after: String,
    pub lang: String,
    /// The language to explain them in.
    pub into: String,
    pub title: String,
    pub author: String,
}

/// Asks `ai`, or else Readest's. `own` are the reader's instructions, in place of Readest's.
pub fn explain(cloud: &Cloud, ai: Option<&crate::services::Service>, p: &Passage, own: Option<&str>, most: Option<u64>) -> Result<Entry> {
    let own = own.map(str::trim).filter(|o| !o.is_empty());
    let system = [("sourceLang", if p.lang.is_empty() { "AUTO" } else { &p.lang }), ("targetLang", &p.into), ("bookTitle", &p.title), ("bookAuthor", &p.author)]
        .iter().fold(own.unwrap_or(PROMPT).to_owned(), |text, (name, value)| text.replace(&format!("{{{{{name}}}}}"), value));
    let asked = json!({ "selectedText": p.text, "before": p.before, "after": p.after, "bookTitle": p.title, "bookAuthor": p.author }).to_string();
    let known = format!("{system}\n{asked}\n{most:?}\n{:?}", ai.map(|a| (&a.id, &a.model)));
    let of = |html: String| Entry { html, source: ai.map_or("Readest Cloud", |a| &a.name).into(), files: no_files() };
    let kept = || KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(html) = kept().get_or_insert_default().get(&known) {
        return Ok(of(html.clone()));
    }
    // ponytail: the answer comes whole. Readest shows it as it is written: worth it if answers take long.
    let reply = match ai {
        Some(ai) => ai.chat(&system, &asked, most)?,
        None => cloud.ask_ai("dictionary", &system, &asked, most).map_err(|e| e.to_string())?,
    };
    let reply = reply.rsplit_once("</think>").map_or(reply.as_str(), |r| r.1).trim();
    let html = if own.is_some() {
        if reply.is_empty() {
            return Err("The AI provider returned an incomplete entry.".into());
        }
        format!("<h1>{}</h1><div class=\"mt-2\">{}</div>", escape(&p.text), markdown(reply))
    } else {
        entry(&p.text, reply)?
    };
    let mut all = kept();
    let all = all.get_or_insert_default();
    if all.len() >= 100 {
        all.clear();
    }
    all.insert(known, html.clone());
    Ok(of(html))
}

fn entry(word: &str, reply: &str) -> Result<String> {
    let json = reply.find('{').zip(reply.rfind('}')).and_then(|(a, b)| serde_json::from_str::<Value>(reply.get(a..=b)?).ok()).ok_or("The AI provider returned an invalid reply.")?;
    let said = |v: &Value, key: &str| escape(v[key].as_str().unwrap_or_default().trim());
    let definition = said(&json, "definition");
    if definition.is_empty() {
        return Err("The AI provider returned an incomplete entry.".into());
    }
    let head = Some(said(&json, "headword")).filter(|h| !h.is_empty()).unwrap_or_else(|| escape(word));
    let mut out = format!("<h1>{head}</h1>");
    let meta: Vec<String> = [said(&json, "pronunciation"), said(&json, "grammar")].into_iter().filter(|m| !m.is_empty()).collect();
    if !meta.is_empty() {
        out += &format!("<p class=\"text-sm faint\">{}</p>", meta.join(" · "));
    }
    out += &format!("<p class=\"mt-2\"><b>{definition}</b></p>");
    let explanation = said(&json, "explanation");
    if !explanation.is_empty() {
        out += &format!("<p class=\"mt-2\">{explanation}</p>");
    }
    for (title, key, what, more, tag) in [("Examples", "examples", "sentence", "explanation", "i"), ("Synonyms", "synonyms", "phrase", "nuance", "b")] {
        let lines: Vec<String> = json[key].as_array().into_iter().flatten().filter(|v| v[what].as_str().is_some_and(|t| !t.trim().is_empty())).map(|v| {
            let more = said(v, more);
            format!("<li><{tag}>{}</{tag}>{}</li>", said(v, what), if more.is_empty() { String::new() } else { format!(" — {more}") })
        }).collect();
        if !lines.is_empty() {
            out += &format!("<h2>{title}</h2><ul>{}</ul>", lines.concat());
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_an_entry() {
        let html = entry("ran", "```json\n{\"headword\":\"run\",\"pronunciation\":\"/rʌn/\",\"definition\":\"move <fast>\",\"examples\":[{\"sentence\":\"She runs.\"},{}],\"synonyms\":[{\"phrase\":\"dash\",\"nuance\":\"shorter\"}]}\n```").unwrap();
        assert!(html.starts_with("<h1>run</h1><p class=\"text-sm faint\">/rʌn/</p>") && html.contains("move &lt;fast&gt;") && html.contains("<li><b>dash</b> — shorter</li>"), "{html}");
        assert_eq!(html.matches("<li>").count(), 2);
        assert!(entry("ran", "{\"headword\":\"run\"}").is_err() && entry("ran", "I can't").is_err());
    }
}

//! Highlights sent to Readwise, or to a server that takes them the same way. After Readest's ReadwiseClient.ts.

use crate::{
    Result,
    library::{Book, Note},
    web,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const SERVER: &str = "https://readwise.io/api/v2";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Readwise {
    pub enabled: bool,
    pub access_token: String,
    pub last_synced_at: u64,
    pub include_cover_image: bool,
    /// Another server that does the same.
    pub base_url: Option<String>,
}

impl Default for Readwise {
    fn default() -> Self {
        Self { enabled: false, access_token: String::new(), last_synced_at: 0, include_cover_image: true, base_url: None }
    }
}

impl Readwise {
    fn url(&self, path: &str) -> String {
        let own = self.base_url.as_deref().map(str::trim).filter(|u| !u.is_empty()).unwrap_or(SERVER);
        format!("{}{path}", own.trim_end_matches('/'))
    }

    /// Whether the token is one.
    pub fn check(&self) -> Result<bool> {
        let answer = web::agent(false).get(self.url("/auth/")).header("authorization", format!("Token {}", self.access_token)).call().map_err(|e| e.to_string())?;
        Ok(answer.status() == 204)
    }

    /// Sends these. How many there were.
    pub fn push(&self, book: &Book, notes: &[Note]) -> Result<usize> {
        let highlights: Vec<Value> = notes.iter().filter_map(|n| self.highlight(book, n)).collect();
        if highlights.is_empty() {
            return Ok(0);
        }
        let mut answer = web::agent(false)
            .post(self.url("/highlights/"))
            .header("authorization", format!("Token {}", self.access_token))
            .send_json(json!({ "highlights": highlights }))
            .map_err(|_| "no internet connection".to_owned())?;
        if answer.status().is_success() {
            return Ok(highlights.len());
        }
        let said = answer.body_mut().with_config().limit(1 << 16).read_to_string().unwrap_or_default();
        let why = serde_json::from_str::<Value>(&said).ok().and_then(|v| v["detail"].as_str().or(v["message"].as_str()).map(str::to_owned));
        Err(why.unwrap_or_else(|| format!("HTTP {}", answer.status().as_u16())))
    }

    fn highlight(&self, book: &Book, n: &Note) -> Option<Value> {
        let marks = n.kind == "bookmark";
        let text = n.text.as_deref().filter(|t| !t.is_empty());
        if n.deleted_at.is_some() || !(marks || matches!(n.kind.as_str(), "annotation" | "excerpt") && text.is_some()) {
            return None;
        }
        let page = n.page;
        let color = match n.color.as_deref() {
            Some("red") => "pink",
            Some("violet") => "purple",
            Some(c @ ("green" | "blue")) => c,
            _ => "yellow",
        };
        let mut out = json!({
            "text": if marks { page.map_or_else(|| format!("Position {}", n.cfi), |p| format!("Page {p}")) } else { text?.to_owned() },
            "title": book.title,
            "author": book.author,
            "source_type": "readest",
            "category": "books",
            "location_type": if page.is_some() { "page" } else { "order" },
            "highlighted_at": jiff::Timestamp::from_millisecond(n.created_at as i64).unwrap_or_default().to_string(),
            "highlight_url": link(&book.hash, n),
            "color": color,
        });
        if !n.note.is_empty() {
            out["note"] = n.note.clone().into();
        }
        if let Some(page) = page {
            out["location"] = page.into();
        }
        // Only an address that anyone can fetch: pictures aren't taken.
        let cover = book.metadata.as_ref().and_then(|m| m["coverImageUrl"].as_str()).filter(|u| self.include_cover_image && u.starts_with("https://") && u.len() < 2048);
        if let Some(cover) = cover {
            out["image_url"] = cover.into();
        }
        Some(out)
    }
}

/// The page of a note at Readest's own site, which opens it in the app.
pub fn link(hash: &str, note: &Note) -> String {
    format!("https://web.readest.com/o/book/{}", part(hash, note))
}

/// The same, for the app itself.
pub fn app_link(hash: &str, note: &Note) -> String {
    format!("readest://book/{}", part(hash, note))
}

fn part(hash: &str, note: &Note) -> String {
    let at = if note.cfi.is_empty() { String::new() } else { format!("?cfi={}", crate::web::encoded(&note.cfi)) };
    format!("{hash}/annotation/{}{at}", note.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_it_takes_is_sent() {
        let book = Book { hash: "abc".into(), title: "A Book".into(), author: "Ann".into(), ..Default::default() };
        let note = Note { id: "n1".into(), kind: "annotation".into(), cfi: "epubcfi(/6/4!/4,/2,/4)".into(), page: Some(7.0), text: Some("Words".into()), color: Some("violet".into()), created_at: 1_700_000_000_000, ..Default::default() };
        let sent = Readwise::default().highlight(&book, &note).unwrap();
        assert_eq!((sent["color"].as_str(), sent["location"].as_f64(), sent["highlighted_at"].as_str()), (Some("purple"), Some(7.0), Some("2023-11-14T22:13:20Z")));
        assert!(sent["highlight_url"].as_str().unwrap().contains("/annotation/n1?cfi=epubcfi("));
        assert!(Readwise::default().highlight(&book, &Note { deleted_at: Some(1), ..note.clone() }).is_none());
        assert!(Readwise::default().highlight(&book, &Note { text: None, ..note }).is_none());
    }
}

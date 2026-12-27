//! Whether there is a newer version of the app: of what is released on GitHub.

use crate::{Result, library::now, web};
use std::{fs, path::Path};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Release {
    pub version: String,
    /// A line each.
    pub notes: Vec<String>,
    pub date: String,
    pub page: String,
}

const LATEST: &str = "https://api.github.com/repos/codingD4vy/readest-native/releases/latest";
const DAY: u64 = 24 * 60 * 60 * 1000;

fn numbers(version: &str) -> Vec<u32> {
    version.trim_start_matches('v').split(['.', '-', '+']).map_while(|n| n.parse().ok()).collect()
}

/// Whether a day has passed since the last look, which this then is.
pub fn is_due(dir: &Path) -> bool {
    let kept = dir.join("Cache").join("last-update-check");
    let last: u64 = fs::read_to_string(&kept).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0);
    let due = now().saturating_sub(last) >= DAY;
    if due {
        let _ = fs::create_dir_all(dir.join("Cache"));
        let _ = fs::write(kept, now().to_string());
    }
    due
}

/// The newest release, if it is newer than this version.
pub fn newer_than(version: &str) -> Result<Option<Release>> {
    let mut answer = web::agent(false).get(LATEST).header("accept", "application/vnd.github+json").header("user-agent", "readest-native").config().http_status_as_error(false).build().call().map_err(|e| e.to_string())?;
    match answer.status().as_u16() {
        // Nothing is released yet.
        404 => return Ok(None),
        200 => {}
        other => return Err(format!("HTTP {other}").into()),
    }
    let said: serde_json::Value = answer.body_mut().read_json().map_err(|e| e.to_string())?;
    Ok(read(&said).filter(|r| numbers(&r.version) > numbers(version)))
}

fn read(said: &serde_json::Value) -> Option<Release> {
    let text = |name: &str| said[name].as_str().unwrap_or_default();
    let notes = text("body").lines().map(|l| l.trim().trim_start_matches(['-', '*', '#', ' ']).replace("**", "")).filter(|l| !l.is_empty()).collect();
    let page = text("html_url").to_owned();
    (page.starts_with("https://github.com/") && !text("tag_name").is_empty()).then(|| Release { version: text("tag_name").trim_start_matches('v').to_owned(), notes, date: text("published_at").chars().take(10).collect(), page })
}

#[test]
fn newer_versions_are_known() {
    let said = serde_json::json!({ "tag_name": "v0.10.1", "html_url": "https://github.com/a/b/releases/tag/v0.10.1", "published_at": "2026-12-27T10:00:00Z", "body": "## New\r\n\r\n- **Fast** pages\r\n* More" });
    let release = read(&said).unwrap();
    assert_eq!((release.notes.join("|").as_str(), release.date.as_str()), ("New|Fast pages|More", "2026-12-27"));
    assert!(numbers(&release.version) > numbers("0.9.9") && numbers("v1.0.0") > numbers("0.10.1") && numbers("0.10.1") == numbers("v0.10.1"));
}

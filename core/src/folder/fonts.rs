//! The reader's own fonts there, as Readest's fonts.ts has them: `Readest/fonts.json` lists them, and a file is in
//! `Readest/fonts/CONTENT ID/`. The later of adding one and deleting it counts, on both sides.

use super::{Answer, Folder, HOME, Trouble, Ways, now};
use crate::{fonts::CustomFont, library::lock};
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, fs};

/// What the list says of one as it is noted here, too.
const SAME: [&str; 4] = ["family", "style", "weight", "variable"];

/// One name, so that it never leads outside its folder.
fn is_plain(name: &str) -> bool {
    !matches!(name, "" | "." | "..") && !name.contains(['/', '\\'])
}

fn added(row: &Value) -> u64 {
    row["addedAt"].as_u64().unwrap_or(0)
}

fn last(row: &Value) -> u64 {
    row["deletedAt"].as_u64().unwrap_or_else(|| added(row))
}

fn file(font: &CustomFont) -> &str {
    font.path.rsplit('/').next().unwrap_or_default()
}

fn folder_of(id: &str) -> String {
    format!("{HOME}/fonts/{id}")
}

impl Folder<'_> {
    fn font_list(&self) -> Answer<BTreeMap<String, Value>> {
        let all = self.place.read(&format!("{HOME}/fonts.json"))?.and_then(|t| serde_json::from_slice::<Value>(&t).ok()).filter(|a| a["schemaVersion"] == 1);
        let rows = all.and_then(|mut a| a["fonts"].as_array_mut().map(std::mem::take)).unwrap_or_default();
        Ok(rows.into_iter().filter(|r| r["filename"].as_str().is_some_and(is_plain)).filter_map(|r| Some((r["contentId"].as_str().filter(|i| is_plain(i))?.to_owned(), r))).collect())
    }

    /// Fonts, both ways. `ways.fonts` are those there were the last time, so one that is gone here since was deleted. Gives
    /// what there is now. Those of others are only listed here; their files come when they are chosen.
    pub fn fonts(&self, ways: &Ways) -> Answer<BTreeMap<String, u64>> {
        let mut rows = self.font_list()?;
        let own = lock(self.library).settings().custom_fonts.clone();
        let here = |id: &str| own.iter().find(|f| f.content_id == id);
        let since = |f: &CustomFont| f.rest.get("downloadedAt").and_then(Value::as_u64).unwrap_or(0);
        let gone = |id: &str, row: &Value| here(id).is_none() && ways.fonts.get(id).is_some_and(|t| *t >= added(row));
        let mut before = BTreeMap::new();
        let mut sent = false;
        if ways.strategy != "receive" {
            for (id, row) in &mut rows {
                if row["deletedAt"].is_null() && gone(id, row) {
                    before.insert(id.clone(), row.clone());
                    row["deletedAt"] = now().into();
                }
            }
            for font in own.iter().filter(|f| !f.unavailable && is_plain(&f.content_id) && is_plain(file(f))) {
                if rows.get(&font.content_id).is_some_and(|r| r["deletedAt"].as_u64().is_none_or(|t| t > since(font))) {
                    continue;
                }
                let (dir, path) = (folder_of(&font.content_id), lock(self.library).dir().join("Fonts").join(&font.path));
                match self.put(&dir, || self.place.send_file(&format!("{dir}/{}", file(font)), &path)) {
                    Err(Trouble::Refused) => return Err(Trouble::Refused),
                    Err(e) => eprintln!("{}: {e}", font.name),
                    Ok(()) => {
                        let mut row = json!({ "contentId": font.content_id, "filename": file(font), "name": font.name, "family": font.family, "byteSize": font.byte_size, "addedAt": if since(font) > 0 { since(font) } else { now() } });
                        SAME[1..].iter().for_each(|k| if let Some(v) = font.rest.get(*k) { row[*k] = v.clone() });
                        rows.insert(font.content_id.clone(), row);
                        sent = true;
                    }
                }
            }
        }
        if ways.strategy != "send" {
            let ends: Vec<&String> = rows.iter().filter(|(id, r)| r["deletedAt"].as_u64().is_some_and(|t| here(id).is_some_and(|f| t > since(f)))).map(|r| r.0).collect();
            let new: Vec<CustomFont> = rows.iter().filter(|(id, r)| r["deletedAt"].is_null() && here(id).is_none() && !gone(id, r)).map(|(id, r)| {
                let bundle = crate::library::id();
                let text = |k: &str| r[k].as_str().unwrap_or_default().to_owned();
                let mut rest: Map<String, Value> = SAME[1..].iter().filter(|k| !r[**k].is_null()).map(|k| ((*k).to_owned(), r[*k].clone())).collect();
                rest.insert("downloadedAt".into(), added(r).into());
                CustomFont { id: bundle.clone(), name: text("name"), path: format!("{bundle}/{}", text("filename")), family: Some(text("family")).filter(|f| !f.is_empty()).unwrap_or_else(|| text("name")), bundle_dir: bundle, byte_size: r["byteSize"].as_u64().unwrap_or(0), content_id: id.clone(), unavailable: true, rest }
            }).collect();
            if !ends.is_empty() || !new.is_empty() {
                let mut library = lock(self.library);
                library.remove_fonts(|f| ends.contains(&&f.content_id));
                library.set(|s| s.custom_fonts.extend(new));
            }
        }
        if sent || !before.is_empty() {
            // Another device may have written it meanwhile: what happened last stays.
            for (id, row) in self.font_list()? {
                if rows.get(&id).is_none_or(|r| last(&row) > last(r)) {
                    rows.insert(id, row);
                }
            }
            for (id, row) in before {
                if !rows[&id]["deletedAt"].is_null() && let Err(e) = self.place.delete_folder(&folder_of(&id)) && e != Trouble::Missing {
                    // Then the next time tries again.
                    eprintln!("{id}: {e}");
                    rows.insert(id, row);
                }
            }
            let all = json!({ "schemaVersion": 1, "fonts": rows.values().collect::<Vec<_>>(), "updatedAt": now() }).to_string();
            self.put(HOME, || self.place.write(&format!("{HOME}/fonts.json"), all.as_bytes(), "application/json"))?;
        }
        Ok(rows.into_iter().filter(|r| r.1["deletedAt"].is_null()).map(|(id, r)| (id, added(&r))).collect())
    }

    /// Gets the file of one. False where it isn't there.
    pub fn font(&self, font: &CustomFont) -> Answer<bool> {
        let to = lock(self.library).dir().join("Fonts").join(&font.path);
        let io = |e: std::io::Error| Trouble::Other(format!("Can't save the file: {e}"));
        fs::create_dir_all(to.parent().unwrap_or(&to)).map_err(io)?;
        let part = to.with_extension("part");
        match self.place.get_file(&format!("{}/{}", folder_of(&font.content_id), file(font)), &part, &|_, _| ()) {
            Err(Trouble::Missing) => return Ok(false),
            done => done?,
        }
        fs::rename(&part, &to).map_err(io)?;
        Ok(true)
    }
}

//! The fonts pages are set in: the system's, those Readest offers, which come with the app, and the
//! reader's own files.

use crate::library::Settings;
use blitz_dom::{FontContext, decode_font_bytes};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    path::Path,
    sync::{LazyLock, Mutex, MutexGuard},
};

macro_rules! faces {
    ($($file:literal)*) => { &[$(include_bytes!(concat!("../fonts/", $file)) as &[u8]),*] };
}

/// Readest's lists, in its order.
pub const SERIF: [&str; 8] = ["Bitter", "Literata", "Merriweather", "Roboto Slab", "Vollkorn", "PT Serif", "Georgia", "Times New Roman"];
pub const SANS_SERIF: [&str; 5] = ["Roboto", "Noto Sans", "Open Sans", "PT Sans", "Helvetica"];
pub const MONOSPACE: [&str; 5] = ["Fira Code", "Consolas", "Courier New", "Lucida Console", "PT Mono"];
pub const CJK_SERIF: [&str; 6] = ["LXGW WenKai GB Screen", "LXGW WenKai TC", "GuanKiapTsingKhai-T", "Source Han Serif CN", "Huiwen-MinchoGBK", "KingHwa_OldSong"];
pub const CJK_SANS_SERIF: [&str; 2] = ["Noto Sans SC", "Noto Sans TC"];

/// Those that come with the app. They are unpacked when a book is set in them.
const BUNDLED: [(&str, &[&[u8]]); 12] = [
    ("Bitter", faces!["Bitter.ttf" "Bitter-Italic.ttf"]),
    ("Literata", faces!["Literata.woff2" "Literata-Italic.woff2"]),
    ("Merriweather", faces!["Merriweather.woff2" "Merriweather-Italic.woff2"]),
    ("Roboto Slab", faces!["RobotoSlab.woff2"]),
    ("Vollkorn", faces!["Vollkorn.woff2" "Vollkorn-Italic.woff2"]),
    ("PT Serif", faces!["PTSerif.woff2" "PTSerif-Italic.woff2" "PTSerif-Bold.woff2" "PTSerif-BoldItalic.woff2"]),
    ("Roboto", faces!["Roboto.woff2" "Roboto-Italic.woff2"]),
    ("Noto Sans", faces!["NotoSans.woff2" "NotoSans-Italic.woff2"]),
    ("Open Sans", faces!["OpenSans.woff2" "OpenSans-Italic.woff2"]),
    ("PT Sans", faces!["PTSans.woff2" "PTSans-Italic.woff2" "PTSans-Bold.woff2" "PTSans-BoldItalic.woff2"]),
    ("Fira Code", faces!["FiraCode.woff2"]),
    ("PT Mono", faces!["PTMono.woff2"]),
];

/// A font file of the reader's, as Readest notes it. The file is under `Fonts` in the library's folder.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CustomFont {
    pub id: String,
    pub name: String,
    pub path: String,
    pub family: String,
    pub bundle_dir: String,
    pub byte_size: u64,
    pub content_id: String,
    /// Its file is still in the cloud: it comes when the reader wants it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unavailable: bool,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

/// What books are written in, and the signs all of it shares.
const SCRIPTS: [&[u8; 4]; 30] = [
    b"Zyyy", b"Zinh", b"Latn", b"Grek", b"Cyrl", b"Armn", b"Geor", b"Hebr", b"Arab", b"Syrc", b"Deva", b"Beng", b"Guru", b"Gujr", b"Orya", b"Taml",
    b"Telu", b"Knda", b"Mlym", b"Sinh", b"Thai", b"Laoo", b"Tibt", b"Mymr", b"Khmr", b"Ethi", b"Hani", b"Hira", b"Kana", b"Hang",
];

/// The system's take tens of ms to list, so they are listed once. Ask for them as the app starts, on
/// some thread, and the first book opens faster.
static FONTS: LazyLock<(Mutex<FontContext>, Vec<String>)> = LazyLock::new(|| {
    let mut fonts = FontContext::default();
    // What has the letters a font lacks is only remembered for text of no language, and is looked for again
    // with every paragraph otherwise: a third of a millisecond each time. So it is asked for here.
    for script in SCRIPTS {
        let _ = fonts.collection.fallback_families(parley::fontique::Script::from_bytes(*script)).count();
    }
    let mut names: Vec<_> = fonts.collection.family_names().filter(|n| !n.starts_with('.')).map(str::to_owned).collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup();
    (Mutex::new(fonts), names)
});

fn known() -> MutexGuard<'static, FontContext> {
    FONTS.0.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn warm() {
    drop(known());
}

/// All there are, among them the ones these settings ask for.
pub fn of(s: &Settings) -> FontContext {
    let mut fonts = known();
    // Where the reader's choice isn't there, Readest's first is next.
    for (name, first) in [(&s.serif_font, "Bitter"), (&s.sans_serif_font, "Roboto"), (&s.monospace_font, "Fira Code")] {
        for name in [name.as_str(), first] {
            if fonts.collection.family_id(name).is_some() {
                break;
            }
            for face in faces(name) {
                let named = parley::fontique::FontInfoOverride { family_name: Some(name), ..Default::default() };
                fonts.collection.register_fonts(face.into(), Some(named));
            }
        }
    }
    fonts.clone()
}

fn faces(name: &str) -> Vec<Vec<u8>> {
    BUNDLED.iter().filter(|b| b.0 == name).flat_map(|b| b.1).map(|f| decode_font_bytes(f).into_owned()).collect()
}

/// A font that comes with the app and this device hasn't got, for an interface to show its name in.
pub fn bundled(name: &str) -> Option<Vec<u8>> {
    let missing = known().collection.family_id(name).is_none();
    missing.then(|| faces(name).into_iter().next()).flatten()
}

/// Whether text can be set in this font.
pub fn has(name: &str) -> bool {
    BUNDLED.iter().any(|b| b.0 == name) || known().collection.family_id(name).is_some()
}

/// What this device has for any font with serifs, any without, and any whose letters are as wide as each other.
pub fn generic() -> &'static [String; 3] {
    use parley::GenericFamily::{Monospace, SansSerif, Serif};
    static NAMES: LazyLock<[String; 3]> = LazyLock::new(|| {
        let of = &mut known().collection;
        [Serif, SansSerif, Monospace].map(|kind| {
            let id = of.generic_families(kind).next();
            id.and_then(|id| of.family_name(id)).unwrap_or_default().to_owned()
        })
    });
    &NAMES
}

/// The names of the system's fonts, in order.
pub fn of_system() -> &'static [String] {
    &FONTS.1
}

/// Takes in a font file of the reader's, and says which family it is of.
pub fn add(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Can't read {}: {e}", path.display()))?;
    let mut fonts = known();
    let added = fonts.collection.register_fonts(decode_font_bytes(&bytes).into_owned().into(), None);
    let family = added.first().and_then(|f| fonts.collection.family_name(f.0)).map(str::to_owned);
    family.ok_or_else(|| format!("{} isn't a font this app can use.", path.file_name().unwrap_or_default().to_string_lossy()))
}

/// Takes in one of the interface's own, for `section::label`.
pub fn give(bytes: &'static [u8]) {
    known().collection.register_fonts(bytes.to_vec().into(), None);
}

/// A font file, unpacked where it is a web font.
pub fn read(path: &Path) -> Option<Vec<u8>> {
    std::fs::read(path).ok().map(|b| decode_font_bytes(&b).into_owned())
}

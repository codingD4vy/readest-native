//! Android owns the lifetime of this task. A fresh launch has no saved task and
//! follows Open Last Book on Start, even if the previous task ended in a book.

use readest_core::{library::Library, reader::Resume};

pub enum Launch {
    Usual,
    Library,
    Resume(String, Resume),
}

pub fn launch(saved: &str, enabled: bool) -> Launch {
    match saved {
        "!external" => Launch::Library,
        "" => Launch::Usual,
        _ if !enabled => Launch::Usual,
        "!library" => Launch::Library,
        _ => match serde_json::from_str::<(String, Resume)>(saved) {
            Ok((hash, state)) => Launch::Resume(hash, state),
            // Old tasks carried the image preview separately. Its offset was in PDF space.
            Err(_) => match serde_json::from_str::<(String, Resume, serde::de::IgnoredAny)>(saved) {
                Ok((hash, state, _)) => Launch::Resume(hash, state),
                Err(_) => Launch::Library,
            },
        },
    }
}

/// Recreating a task must never trigger a download, a sign-in or a missing-file prompt.
pub fn available(library: &Library, hash: &str) -> bool {
    library.book(hash).is_some_and(|book| {
        book.deleted_at.is_none() && book.downloaded_at.is_some() && book.can_open()
            && !book.is_audiobook() && library.book_path(book).is_file()
    })
}

#[cfg(target_os = "android")]
pub use android::remember;

#[cfg(target_os = "android")]
mod android {
    use super::Resume;
    use crate::reader::Reader;
    use jni::{EnvUnowned, objects::{JClass, JString}};
    use std::sync::Mutex;

    #[derive(Clone)]
    enum Current {
        Disabled,
        Library,
        Reading(String, Resume),
    }

    static CURRENT: Mutex<Current> = Mutex::new(Current::Library);

    // The activity is on another thread. Keep only the visible position here
    // and serialize once, when Android asks for this task's instance state.
    pub fn remember(reader: Option<&Reader>, enabled: bool) {
        let mut current = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
        if !enabled {
            *current = Current::Disabled;
        } else if let Some(reader) = reader {
            let state = Resume { read_at: reader.read_at, viewport: reader.page.as_ref().map(|p| p.viewport) };
            if let Current::Reading(hash, saved) = &mut *current && *hash == reader.book.hash {
                *saved = state;
            } else {
                *current = Current::Reading(reader.book.hash.clone(), state);
            }
        } else {
            *current = Current::Library;
        }
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_com_readest_native_1app_ReadestActivity_checkpoint<'a>(mut env: EnvUnowned<'a>, _: JClass<'a>) -> JString<'a> {
        env.with_env(|env| {
            let current = CURRENT.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let session = match current {
                Current::Disabled => String::new(),
                Current::Library => "!library".into(),
                Current::Reading(hash, state) => serde_json::to_string(&(hash, state)).unwrap_or_else(|_| "!library".into()),
            };
            env.new_string(session)
        }).resolve::<jni::errors::LogErrorAndDefault>()
    }
}

#[test]
fn interrupted_task_is_independent_of_an_ordinary_launch() {
    let state = Resume { read_at: 30, viewport: None };
    let saved = serde_json::to_string(&("hash", state)).unwrap();
    assert!(matches!(launch(&saved, true), Launch::Resume(hash, s) if hash == "hash" && s.read_at == 30));
    assert!(matches!(launch(&saved, false), Launch::Usual));
    assert!(matches!(launch("!library", true), Launch::Library));
    assert!(matches!(launch("malformed", true), Launch::Library));
    for enabled in [true, false] {
        assert!(matches!(launch("", enabled), Launch::Usual));
        assert!(matches!(launch("!external", enabled), Launch::Library));
    }
    let settings: crate::mods::Mods = serde_json::from_str("{}").unwrap();
    assert!(settings.restore_interrupted_session);
    let disabled: crate::mods::Mods = serde_json::from_str(r#"{"restoreInterruptedSession":false}"#).unwrap();
    assert!(!disabled.restore_interrupted_session);
}

#[test]
fn reflow_checkpoint_keeps_the_viewport_and_accepts_older_pdf_tasks() {
    let mut task = serde_json::json!(["book", {"read_at": 30, "viewport": {
        "section": 4, "part": 0.5, "zoom": 1.0, "pan": [0.0, 0.0],
        "size": [412.0, 840.0], "strip": [[4, 2], 42.5],
        "reflow": {"quality": "fast", "math": "text", "notes": "inline"}
    }}]);
    let Launch::Resume(hash, state) = launch(&task.to_string(), true) else { panic!("missing reflow task") };
    assert_eq!(serde_json::to_value((hash, state)).unwrap(), task);
    assert!(matches!(launch(&task.to_string(), false), Launch::Usual));
    task[1]["viewport"].as_object_mut().unwrap().remove("reflow");
    task.as_array_mut().unwrap().push(serde_json::json!({"offset": 42.5}));
    let Launch::Resume(_, old) = launch(&task.to_string(), true) else { panic!("missing older task") };
    assert!(old.viewport.unwrap().reflow.is_none());
}

#[test]
fn interrupted_task_requires_a_local_available_book() {
    use std::path::Path;
    use readest_core::library::copy_in;
    let dir = std::env::temp_dir().join(format!("readest-resume-{}", uuid::Uuid::new_v4()));
    let mut library = Library::open(dir.clone()).unwrap();
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/tests/data/sample-alice.epub");
    let book = copy_in(&dir, &sample).unwrap();
    let hash = book.hash.clone();
    let path = library.book_path(&book);
    library.add(book);
    assert!(available(&library, &hash));
    assert!(!available(&library, "unknown"));
    library.update(&hash, |book| book.deleted_at = Some(1));
    assert!(!available(&library, &hash));
    library.update(&hash, |book| book.deleted_at = None);
    std::fs::remove_file(path).unwrap();
    assert!(!available(&library, &hash));
    drop(library);
    std::fs::remove_dir_all(dir).unwrap();
}

//! The voices that a computer has itself, for when Readest's don't answer: Windows' and a Mac's own, and eSpeak's on Linux,
//! if that is installed. A phone's are in `ReadestActivity.java`.

use std::process::{Command, Stdio};

/// Each on a line with its id, its language, and what that is called, as a phone tells of its own.
pub fn voices() -> String {
    let all = here::voices().unwrap_or_default();
    all.into_iter().map(|(id, lang)| format!("{id}\t{lang}\t{}\n", called(&lang))).collect()
}

/// The sound of a text, as a file has it.
pub fn say(text: &str, voice: &str) -> Result<Vec<u8>, String> {
    here::say(text, voice)
}

/// What Readest calls a language, as `English (United States)`.
fn called(lang: &str) -> String {
    let known = readest_core::speech::VOICES.iter().find(|v| v.lang.eq_ignore_ascii_case(lang));
    known.map_or_else(|| lang.to_owned(), |v| v.language.to_owned())
}

/// What a program says to a text it is given.
#[cfg_attr(windows, allow(dead_code))]
fn run(program: &str, args: &[&str], text: &str) -> Result<Vec<u8>, String> {
    use std::io::Write;
    let mut child = Command::new(program).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| format!("{program}: {e}"))?;
    let mut to = child.stdin.take().expect("it is piped");
    let text = text.to_owned();
    std::thread::spawn(move || drop(to.write_all(text.as_bytes())));
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() { Ok(out.stdout) } else { Err(format!("{program}: {}", out.status)) }
}

#[cfg(windows)]
mod here {
    use windows::{Media::SpeechSynthesis::{SpeechSynthesizer, VoiceInformation}, Storage::Streams::DataReader, core::Result};

    fn name(v: &VoiceInformation) -> Result<(String, String)> {
        Ok((v.DisplayName()?.to_string(), v.Language()?.to_string()))
    }

    pub fn voices() -> Option<Vec<(String, String)>> {
        Some(SpeechSynthesizer::AllVoices().ok()?.into_iter().filter_map(|v| name(&v).ok()).collect())
    }

    pub fn say(text: &str, voice: &str) -> std::result::Result<Vec<u8>, String> {
        let said = || -> Result<Vec<u8>> {
            let speaks = SpeechSynthesizer::new()?;
            if let Some(v) = SpeechSynthesizer::AllVoices()?.into_iter().find(|v| name(v).is_ok_and(|n| n.0 == voice)) {
                speaks.SetVoice(&v)?;
            }
            let stream = speaks.SynthesizeTextToStreamAsync(&text.into())?.join()?;
            let size = stream.Size()? as u32;
            let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
            reader.LoadAsync(size)?.join()?;
            let mut out = vec![0; size as usize];
            reader.ReadBytes(&mut out)?;
            Ok(out)
        };
        said().map_err(|e| e.message())
    }
}

#[cfg(target_os = "macos")]
mod here {
    /// Those that Readest leaves out, as they are for fun.
    const NOT: [&str; 30] = [
        "Albert", "Bad News", "Bahh", "Bells", "Boing", "Bubbles", "Cellos", "Eddy", "Flo", "Fred", "Good News", "Grandma", "Grandpa", "Jester", "Junior", "Kathy", "Organ", "Ralph", "Reed", "Rocko",
        "Sandy", "Shelley", "Superstar", "Trinoids", "Whisper", "Wobble", "Zarvox", "Deranged", "Hysterical", "Pipe Organ",
    ];

    pub fn voices() -> Option<Vec<(String, String)>> {
        let all = super::run("say", &["-v", "?"], "").ok()?;
        Some(super::listed(&String::from_utf8_lossy(&all)).into_iter().filter(|v| !NOT.iter().any(|n| v.0.contains(n))).collect())
    }

    pub fn say(text: &str, voice: &str) -> Result<Vec<u8>, String> {
        let at = std::env::temp_dir().join(format!("readest-say-{}.wav", uuid::Uuid::new_v4()));
        let said = super::run("say", &["-v", voice, "-o", &at.to_string_lossy(), "--file-format=WAVE", "--data-format=LEI16@22050", "-f", "-"], text);
        let sound = said.and_then(|_| std::fs::read(&at).map_err(|e| e.to_string()));
        let _ = std::fs::remove_file(&at);
        sound
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod here {
    pub fn voices() -> Option<Vec<(String, String)>> {
        let all = super::run("espeak-ng", &["--voices"], "").ok()?;
        // Pty, language, age and gender, name, file.
        let lines = String::from_utf8_lossy(&all).lines().skip(1).filter_map(|l| {
            let mut words = l.split_whitespace().skip(1);
            let (lang, name) = (words.next()?, words.nth(1)?);
            let of = lang.split_once('-').map_or_else(|| lang.to_owned(), |(base, region)| if region.len() == 2 { format!("{base}-{}", region.to_uppercase()) } else { lang.to_owned() });
            Some((format!("eSpeak {} [{lang}]", name.replace('_', " ")), of))
        }).collect();
        Some(lines)
    }

    pub fn say(text: &str, voice: &str) -> Result<Vec<u8>, String> {
        let lang = voice.rsplit_once('[').map_or("en", |v| v.1.trim_end_matches(']'));
        super::run("espeak-ng", &["-v", lang, "--stdin", "--stdout"], text)
    }
}

/// What a Mac's `say -v ?` lists: a name, which can have spaces, a language, and a sample after a `#`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn listed(all: &str) -> Vec<(String, String)> {
    all.lines().filter_map(|l| {
        let (name, lang) = l.split('#').next()?.trim_end().rsplit_once(' ')?;
        Some((name.trim().to_owned(), lang.replace('_', "-")))
    }).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_macs_voices_are_read() {
        let all = "Alex                en_US    # Most people recognize me by my voice.\nBad News            en_US    # The light.\nAmélie (Enhanced)   fr_CA    # Bonjour\n";
        assert_eq!(super::listed(all)[2], ("Amélie (Enhanced)".to_owned(), "fr-CA".to_owned()));
    }
}

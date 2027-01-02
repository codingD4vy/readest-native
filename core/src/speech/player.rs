//! Plays sentences one after the other, and knows at any time which word is heard. A thread gets the
//! next ones ready ahead of time; the sound device takes them from there.

use super::{Pace, Say, Trouble, find, roles::Cast, sound, text::Line, voice_for, words_in};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::{
    collections::{HashMap, VecDeque}, ops::Range,
    sync::{Arc, Condvar, Mutex, MutexGuard, atomic::{AtomicBool, Ordering}, mpsc}, thread, time::{Duration, Instant},
};

/// So much is got ready ahead, in seconds as they are heard, and in sentences.
const AHEAD: f32 = 45.0;
const LINES_AHEAD: usize = 12;
/// So many sentences in a row may be out of reach before it stops.
const SKIPS: usize = 3;

/// A sentence as its voice said it, without the silence around it.
struct Clip {
    samples: Vec<f32>,
    rate: u32,
    /// When each word begins, and where it is in the line's text.
    words: Vec<(f32, Range<usize>)>,
}

impl Clip {
    fn seconds(&self) -> f32 {
        self.samples.len() as f32 / self.rate as f32
    }
}

/// One ready to be heard, at the device's rate and the reader's speed.
struct Chunk {
    line: usize,
    clip: Arc<Clip>,
    samples: Vec<f32>,
    /// Silence before it, in samples.
    gap: usize,
    /// First second included in samples, at the original speed.
    start: f32,
}

/// What was heard last.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Now {
    pub line: usize,
    /// Of its sound at normal speed, in seconds.
    pub at: f32,
    pub word: Option<Range<usize>>,
    pub playing: bool,
    /// It should play, but the next sentence isn't there yet.
    pub waits: bool,
    /// The last sentence has been heard, and no more come.
    pub done: bool,
    /// More sentences should be added soon.
    pub hungry: bool,
    pub trouble: Option<String>,
}

struct State {
    lines: Vec<Arc<Line>>,
    /// No more come.
    whole: bool,
    /// The next one to get ready, and how far into it to start.
    next: usize,
    skip: f32,
    /// Counts up whenever what was got ready is no longer wanted.
    turn: u64,
    chunks: VecDeque<Chunk>,
    /// How far into the first of them it is, its gap too.
    pos: usize,
    now: Option<(usize, f32, Option<Range<usize>>)>,
    playing: bool,
    pause_after: bool,
    deadline: Option<Instant>,
    last_section: Option<usize>,
    fade: SleepFade,
    attack: usize,
    begin_word: Option<(usize, usize)>,
    /// From a sentence to another, again and again.
    again: Option<(usize, usize)>,
    pace: Pace,
    voices: HashMap<String, String>,
    /// Those who speak in the book with a voice of their own.
    cast: Arc<Cast>,
    /// Readest's voices answer, as far as is known.
    online: bool,
    device: u32,
    skipped: usize,
    trouble: Option<String>,
    /// How long sentences are, once their sound is known; and how fast that voice speaks.
    lengths: HashMap<(String, usize), f32>,
    speech: (f32, f32),
    quit: bool,
}

impl State {
    fn ahead(&self) -> f32 {
        self.chunks.iter().map(|c| c.gap + c.samples.len()).sum::<usize>().saturating_sub(self.pos) as f32 / self.device.max(1) as f32
    }

    fn wants(&self) -> bool {
        self.next < self.lines.len() && self.trouble.is_none() && self.device > 0 && self.chunks.len() < LINES_AHEAD && self.ahead() < AHEAD
    }

    fn aim(&mut self, line: usize, skip: f32) {
        self.begin_word = None;
        (self.chunks, self.pos) = (VecDeque::new(), 0);
        (self.next, self.skip, self.skipped, self.trouble) = (line, skip, 0, None);
        self.turn += 1;
        self.now = (line < self.lines.len()).then_some((line, skip, None));
    }

    /// What is ready may be the wrong next one, the one that is heard isn't.
    fn rest_anew(&mut self) {
        if let Some((line, ..)) = self.now {
            self.chunks.truncate(self.chunks.front().is_some_and(|c| c.line == line) as usize);
            (self.next, self.turn) = (after(self.again, line + !self.chunks.is_empty() as usize), self.turn + 1);
            self.skip = 0.0;
        }
    }

    fn voice(&self, lang: &str) -> &'static str {
        voice_for(lang, self.voices.get(lang.split('-').next().unwrap_or(lang)).map(|v| &**v), self.online)
    }

    fn seek(&mut self, line: usize, seconds: f32) {
        self.begin_word = None;
        self.attack = self.device as usize / 200;
        if self.deadline.is_none() {
            // A seek has its own attack. Recompute any chapter fade from the new position.
            self.fade = SleepFade::new(self.fade.enabled);
        }
        // Keep the worker and the rest of the queue when the target is already decoded.
        if self.trouble.is_none() && let Some(i) = self.chunks.iter().position(|c| c.line == line && seconds >= c.start) {
            self.chunks.drain(..i);
            let c = &self.chunks[0];
            let fraction = (seconds - c.start) / (c.clip.seconds() - c.start).max(f32::EPSILON);
            self.pos = c.gap + ((fraction * c.samples.len() as f32) as usize).min(c.samples.len().saturating_sub(1));
            self.now = Some((line, seconds, None));
        } else {
            self.aim(line, seconds);
        }
    }

    /// Count only buffered audio. Until the end is in sight the volume stays unchanged.
    fn remaining(&self) -> Option<usize> {
        if let Some(end) = self.deadline {
            return Some((end.saturating_duration_since(Instant::now()).as_secs_f64() * self.device as f64) as usize);
        }
        let section = self.last_section?;
        let mut samples: usize = 0;
        for c in &self.chunks {
            if self.lines[c.line].section != section {
                return Some(samples.saturating_sub(self.pos));
            }
            samples += c.gap + c.samples.len();
        }
        // A temporary end of the queue is not the end of a chapter.
        self.lines.get(self.next).map_or(self.whole, |next| next.section != section).then(|| samples.saturating_sub(self.pos))
    }

    /// Fills what the device plays next.
    fn fill(&mut self, out: &mut [f32]) {
        out.fill(0.0);
        if self.playing && let Some(chunk) = self.chunks.front() {
            if let Some((line, offset)) = self.begin_word.take() && line == chunk.line {
                // Untimed recordings keep their sentence boundary.
                if let Some((seconds, _)) = chunk.clip.words.iter().find(|(_, word)| word.contains(&offset)) {
                    self.pos = chunk.gap + ((*seconds / chunk.clip.seconds() * chunk.samples.len() as f32) as usize).min(chunk.samples.len().saturating_sub(1));
                    self.attack = self.device as usize / 200;
                }
            }
        }
        let remaining = self.remaining();
        let limit = remaining.unwrap_or(usize::MAX).min(out.len());
        let out = &mut out[..limit];
        let mut done = 0;
        while self.playing && done < out.len() {
            let Some(chunk) = self.chunks.front() else { break };
            if self.pos < chunk.gap {
                let n = (chunk.gap - self.pos).min(out.len() - done);
                (self.pos, done) = (self.pos + n, done + n);
                continue;
            }
            let from = self.pos - chunk.gap;
            let n = (chunk.samples.len() - from).min(out.len() - done);
            let audio = &mut out[done..done + n];
            audio.copy_from_slice(&chunk.samples[from..from + n]);
            if self.attack > 0 {
                let length = self.device as usize / 200;
                for x in audio.iter_mut().take(self.attack) {
                    *x *= 1. - self.attack as f32 / length as f32;
                    self.attack -= 1;
                }
            }
            self.fade.apply(audio, remaining.map(|left| left - done), self.device as usize, self.last_section.is_some());
            (self.pos, done) = (self.pos + n, done + n);
            let clip = &chunk.clip;
            // The samples left, not those gone: a sentence may have been entered in its middle.
            let left = (chunk.samples.len() - from - n) as f32 / self.device as f32 * self.pace.rate;
            let at = (clip.seconds() - left).max(0.0);
            let word = clip.words.iter().rev().find(|w| w.0 <= at).map(|w| w.1.clone());
            self.now = Some((chunk.line, at, word));
            if from + n == chunk.samples.len() {
                self.chunks.pop_front();
                self.pos = 0;
                if self.pause_after {
                    self.playing = false;
                }
            }
        }
    }
}

struct SleepFade {
    enabled: bool,
    length: Option<usize>,
    gain: f32,
}

impl SleepFade {
    fn new(enabled: bool) -> Self {
        Self { enabled, length: None, gain: 1. }
    }

    fn apply(&mut self, audio: &mut [f32], left: Option<usize>, rate: usize, chapter: bool) {
        let left = left.filter(|_| self.enabled);
        let length = left.map_or(0, |samples| *self.length.get_or_insert_with(|| {
            // Keep the first two thirds clear. For a chapter we may only
            // know the boundary once its final sentences are buffered.
            let span = if chapter { (samples / 3).max(rate * AHEAD as usize) } else { samples / 3 };
            span.min(15 * 60 * rate).min(samples).max(1)
        }));
        let left = left.unwrap_or(usize::MAX);
        if self.gain == 1. && left.saturating_sub(audio.len()) >= length { return }
        // Cancelling or extending an active timer brings speech back gently.
        let rise = 1. / (2 * rate.max(1)) as f32;
        for (i, x) in audio.iter_mut().enumerate() {
            let remaining = left.saturating_sub(i + 1);
            let target = if remaining >= length { 1. } else {
                // Zero slope at both ends, about -7.5 dB halfway and -22 dB at 3/4.
                let elapsed = 1. - remaining as f32 / length as f32;
                let quiet = 1. - elapsed * elapsed;
                quiet * quiet * quiet
            };
            self.gain = target.min(self.gain + rise);
            *x *= self.gain;
        }
    }
}

struct Shared {
    state: Mutex<State>,
    /// Something changed that the thread waits for.
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Somewhere to be heard: takes a function that fills samples, of one channel, and gives how many a
/// second it wants, and something that keeps it going.
pub type Open = Box<dyn FnOnce(Fill, Failed) -> Result<(u32, Box<dyn Send>), String> + Send>;
pub type Fill = Box<dyn FnMut(&mut [f32]) + Send>;
pub type Failed = Box<dyn Fn(String) + Send>;

/// Reads sentences aloud, until it is dropped.
pub struct Player {
    shared: Arc<Shared>,
    _device: Box<dyn Send>,
}

impl Player {
    pub fn new(say: Say, open: Open, pace: Pace, voices: HashMap<String, String>, pause_after: bool) -> Result<Self, String> {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                lines: Vec::new(), whole: false, next: 0, skip: 0.0, turn: 0, chunks: VecDeque::new(), pos: 0, now: None, playing: false, pause_after,
                deadline: None, last_section: None, fade: SleepFade::new(false), attack: 0, begin_word: None, again: None, pace, voices, cast: Arc::default(), online: true, device: 0, skipped: 0, trouble: None, lengths: HashMap::new(), speech: (0.0, 0.0), quit: false,
            }),
            changed: Condvar::new(),
        });
        let (from, bad) = (shared.clone(), shared.clone());
        let fill: Fill = Box::new(move |out| {
            from.lock().fill(out);
            from.changed.notify_one();
        });
        let (rate, device) = open(fill, Box::new(move |e| {
            let mut s = bad.lock();
            (s.trouble, s.playing) = (Some(e), false);
        }))?;
        shared.lock().device = rate;
        let worker = shared.clone();
        thread::Builder::new().name("voice".into()).spawn(move || work(&worker, &say)).map_err(|e| e.to_string())?;
        Ok(Self { shared, _device: device })
    }

    fn change<T>(&self, change: impl FnOnce(&mut State) -> T) -> T {
        let out = change(&mut self.shared.lock());
        self.shared.changed.notify_one();
        out
    }

    /// Reads these from now on, from one of them on.
    pub fn read(&self, lines: Vec<Arc<Line>>, from: usize) {
        self.read_from(lines, from, None);
    }

    pub fn read_from(&self, lines: Vec<Arc<Line>>, from: usize, word: Option<usize>) {
        self.change(|s| {
            (s.lines, s.whole, s.playing, s.again) = (lines, false, true, None);
            s.lengths.clear();
            s.aim(from, 0.0);
            s.begin_word = word.map(|w| (from, w));
        });
    }

    pub fn go_word(&self, line: usize, offset: usize) {
        self.change(|s| {
            s.seek(line, 0.);
            s.begin_word = Some((line, offset));
            s.playing = true;
        });
    }

    /// Those that come after them; none when the book ends.
    pub fn add(&self, more: Vec<Arc<Line>>) {
        self.change(|s| {
            s.whole = more.is_empty();
            s.lines.extend(more);
        });
    }

    /// What comes after the first so many of them is this instead.
    pub fn go_on_with(&self, kept: usize, rest: Vec<Arc<Line>>) {
        self.change(|s| {
            s.lines.truncate(kept);
            s.lines.extend(rest);
            s.lengths.retain(|(_, line), _| *line < kept);
            s.chunks.retain(|c| c.line < kept);
            (s.whole, s.next, s.turn) = (false, s.next.min(kept), s.turn + 1);
            s.skip = 0.0;
        });
    }

    pub fn play(&self, on: bool) {
        self.change(|s| {
            s.playing = on;
            if on && s.trouble.take().is_some() {
                // Once more, from where it went wrong.
                let (line, at) = s.now.as_ref().map_or((0, 0.0), |n| (n.0, n.1));
                s.aim(line, at);
            }
        });
    }

    pub fn go(&self, line: usize, seconds: f32) {
        self.change(|s| s.seek(line, seconds));
    }

    pub fn sleep(&self, deadline: Option<Instant>, section: Option<usize>, fade: bool) {
        self.change(|s| {
            if (s.deadline, s.last_section, s.fade.enabled) != (deadline, section, fade) {
                (s.deadline, s.last_section) = (deadline, section);
                s.fade = SleepFade { gain: s.fade.gain, ..SleepFade::new(fade) };
            }
        });
    }

    /// Another speed or voice: the sentence begins again with it.
    pub fn set(&self, pace: Option<Pace>, voice: Option<(&str, &str)>) {
        self.change(|s| {
            let rate = s.pace.rate;
            s.pace = pace.unwrap_or(s.pace);
            if voice.is_none() && rate == s.pace.rate {
                s.rest_anew();
                return;
            }
            if let Some((lang, id)) = voice {
                s.voices.insert(lang.split('-').next().unwrap_or(lang).to_owned(), id.to_owned());
                (s.speech, s.lengths, s.online) = ((0.0, 0.0), HashMap::new(), true);
            }
            let line = s.now.as_ref().map_or(s.next, |n| n.0);
            s.aim(line, 0.0);
        });
    }

    /// From the next sentence on, these speak for themselves.
    pub fn cast(&self, cast: Arc<Cast>) {
        self.change(|s| {
            s.cast = cast;
            s.rest_anew();
        });
    }

    pub fn pause_after(&self, on: bool) {
        self.change(|s| s.pause_after = on);
    }

    /// From one sentence to another again and again, or on as usual.
    pub fn repeat(&self, lines: Option<(usize, usize)>) {
        self.change(|s| {
            s.again = lines;
            s.rest_anew();
        });
    }

    pub fn voice(&self, lang: &str) -> &'static str {
        self.shared.lock().voice(lang)
    }

    pub fn now(&self) -> Option<Now> {
        let s = self.shared.lock();
        let (line, at, word) = s.now.clone()?;
        let out = s.chunks.is_empty();
        Some(Now {
            line, at, word, playing: s.playing,
            waits: s.playing && out && s.trouble.is_none() && !(s.whole && s.next >= s.lines.len()),
            done: out && s.whole && s.next >= s.lines.len() && s.pos == 0 || s.last_section.is_some() && s.remaining() == Some(0),
            hungry: !s.whole && s.next + LINES_AHEAD >= s.lines.len(),
            trouble: s.trouble.clone(),
        })
    }

    /// How long some of the sentences take at normal speed, in seconds each, and whether that is
    /// known or guessed from their letters (Readest's ttsDuration.ts).
    pub fn lengths(&self, lines: Range<usize>) -> Vec<(f32, bool)> {
        let s = self.shared.lock();
        lines.map(|i| {
            let line = &s.lines[i];
            if let Some(cut) = &line.cut {
                return ((cut.to - cut.from) as f32, true);
            }
            if let Some(known) = s.lengths.get(&(s.voice(&line.lang).to_owned(), i)) {
                return (*known, true);
            }
            let cjk = ["zh", "ja", "ko"].iter().any(|l| line.lang.starts_with(l));
            let speed = if s.speech.1 > 0.0 { s.speech.0 / s.speech.1 } else if cjk { 4.5 } else { 15.0 };
            ((letters(&line.text) / speed).max(0.3), false)
        }).collect()
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.change(|s| (s.quit, s.playing) = (true, false));
    }
}

fn letters(text: &str) -> f32 {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(|w| w.chars().count() + 1).sum::<usize>().saturating_sub(1) as f32
}

/// The sentence to come after the one before this.
fn after(again: Option<(usize, usize)>, next: usize) -> usize {
    match again {
        Some((from, to)) if next == to + 1 => from,
        _ => next,
    }
}

fn work(shared: &Shared, say: &Say) {
    // Sentences are heard again after a jump back, or another speed.
    let mut heard: VecDeque<((String, String), Arc<Clip>)> = VecDeque::new();
    let mut tape = super::narrated::Tape::default();
    loop {
        let mut s = shared.lock();
        while !s.quit && !s.wants() {
            s = shared.changed.wait(s).unwrap_or_else(|e| e.into_inner());
        }
        if s.quit {
            return;
        }
        let (turn, at, line, pace, device, skip) = (s.turn, s.next, s.lines[s.next].clone(), s.pace, s.device, s.skip);
        let voice = s.voice(&line.lang);
        let parts = if line.cut.is_some() || s.cast.characters.is_empty() { Vec::new() } else { s.cast.parts(&s.lines, at) };
        // Its pause belongs before it, but goes by the sentence before.
        let before = s.chunks.back().map(|c| c.line).or(s.now.as_ref().map(|n| n.0).filter(|&n| n != at)).map(|b| s.lines[b].clone());
        drop(s);

        let spoken = line.spoken();
        let voices = parts.iter().map(|p| p.1.as_deref().unwrap_or(voice)).collect::<Vec<_>>().join(" ");
        let key = (if parts.is_empty() { voice.to_owned() } else { voices }, spoken.clone());
        let clip = match heard.iter().find(|h| h.0 == key) {
            // The narrator reads by itself, as it was recorded.
            _ if line.cut.is_some() => tape.play(line.cut.as_ref().expect("just looked")).map(|(samples, rate)| Arc::new(Clip { samples, rate, words: Vec::new() })).map_err(Trouble::Stop),
            Some(h) => Ok(h.1.clone()),
            None if parts.is_empty() => get(say, &line.text, &line.lang, voice, &|| shared.lock().turn != turn).map(Arc::new),
            None => in_parts(say, &line, &parts, voice, &pace, &|| shared.lock().turn != turn).map(Arc::new),
        };
        let mut chunk = None;
        if let Ok(clip) = &clip {
            if line.cut.is_none() && !heard.iter().any(|h| h.0 == key) {
                heard.push_back((key, clip.clone()));
                // A few minutes of speech.
                if heard.len() > 60 {
                    heard.pop_front();
                }
            }
            let from = ((skip * clip.rate as f32) as usize).min(clip.samples.len().saturating_sub(1));
            let mut samples = sound::resample(&sound::stretch(&clip.samples[from..], clip.rate, pace.rate), clip.rate, device);
            if line.cut.is_none() {
                sound::fade_edges(&mut samples, device);
            }
            let gap = before.filter(|_| line.cut.is_none()).map_or(0.0, |b| pace.after(&b.text, (b.section, b.block) != (line.section, line.block)));
            chunk = Some(Chunk { line: at, clip: clip.clone(), samples, start: skip, gap: (gap * device as f32) as usize });
        }

        let mut s = shared.lock();
        if s.quit {
            return;
        }
        if s.turn != turn {
            continue;
        }
        let own = |id| find(id).is_some_and(|v| v.is_phones());
        if matches!(clip, Err(Trouble::Stop(_) | Trouble::Offline(_))) && s.online && s.lengths.is_empty() && !own(voice) {
            // Nothing is heard of the online voices: the phone reads with its own, where it has one for this.
            s.online = false;
            if own(s.voice(&line.lang)) {
                continue;
            }
            s.online = true;
        }
        match clip {
            Ok(clip) => {
                s.lengths.insert((voice.to_owned(), at), clip.seconds());
                let letters = letters(&line.text);
                if letters >= 10.0 {
                    s.speech = (s.speech.0 + letters, s.speech.1 + clip.seconds());
                }
                s.chunks.extend(chunk);
                (s.skip, s.skipped) = (0.0, 0);
                s.next = after(s.again, at + 1);
            }
            Err(Trouble::Stop(e)) => (s.trouble, s.playing) = (Some(e), false),
            Err(Trouble::Offline(e)) if s.skipped >= SKIPS => (s.trouble, s.playing) = (Some(e), false),
            Err(e) => {
                s.skipped += matches!(e, Trouble::Offline(_)) as usize;
                s.skip = 0.0;
                s.next = after(s.again, at + 1);
                if s.chunks.is_empty() && s.next < s.lines.len() {
                    // So that it doesn't seem to be at a sentence that won't be heard.
                    s.now = Some((s.next, 0.0, None));
                }
            }
        }
    }
}

/// A sentence with more than one voice in it, or another than the reading one.
fn in_parts(say: &Say, line: &Line, parts: &[(Range<usize>, Option<String>)], voice: &str, pace: &Pace, stale: &dyn Fn() -> bool) -> Result<Clip, Trouble> {
    let mut whole: Option<(Clip, &str)> = None;
    for (at, own) in parts {
        let text = &line.text[at.clone()];
        let own = own.as_deref().filter(|v| find(v).is_some());
        // Whose voice doesn't answer is read as the rest is.
        let mut clip = own.and_then(|v| get(say, text, &line.lang, v, stale).ok()).map_or_else(|| get(say, text, &line.lang, voice, stale), Ok)?;
        clip.words.iter_mut().for_each(|w| w.1 = w.1.start + at.start..w.1.end + at.start);
        whole = Some((match whole {
            None => clip,
            Some((mut all, before)) => {
                // As between two sentences.
                all.samples.resize(all.samples.len() + (pace.after(before, false) * pace.rate * all.rate as f32) as usize, 0.0);
                let from = all.seconds();
                all.samples.extend(if clip.rate == all.rate { clip.samples } else { sound::resample(&clip.samples, clip.rate, all.rate) });
                all.words.extend(clip.words.into_iter().map(|(t, w)| (t + from, w)));
                all
            }
        }, text));
    }
    whole.map(|w| w.0).ok_or(Trouble::Skip)
}

/// Asks the voice, three times if it must, unless it is no longer wanted.
fn get(say: &Say, text: &str, lang: &str, voice: &str, stale: &dyn Fn() -> bool) -> Result<Clip, Trouble> {
    let mut last = Trouble::Skip;
    let spoken = text.split_whitespace().collect::<Vec<_>>().join(" ");
    for attempt in 1..=3 {
        match super::spoken::say(say, &spoken, lang, voice) {
            Ok(said) => {
                let (samples, rate) = sound::decode(said.sound).map_err(|_| Trouble::Skip)?;
                let part = sound::speech(&samples, rate);
                let lead = part.start as f32 / rate as f32;
                // Some voices count from the first word, not from the beginning.
                let late = (lead - said.words.first().map_or(lead, |w| w.at)).max(0.0);
                let places = words_in(text, &said.words);
                let words = said.words.iter().zip(places).filter_map(|(w, p)| Some(((w.at + late - lead).max(0.0), p?))).collect();
                return Ok(Clip { samples: samples[part].to_vec(), rate, words });
            }
            Err(Trouble::Offline(e)) => last = Trouble::Offline(e),
            Err(e) => return Err(e),
        }
        if stale() {
            break;
        }
        thread::sleep(Duration::from_millis(200 * attempt));
    }
    Err(last)
}

/// A voice that says something once, for one who chooses. It is silent when this goes.
pub struct Preview(Arc<AtomicBool>);

impl Drop for Preview {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Has a voice say this. Tells when it is heard (`Ok(true)`) and when it is done; or why it can't be.
pub fn preview(say: Say, open: Open, text: String, lang: String, voice: String, told: impl Fn(Result<bool, String>) + Send + 'static) -> Preview {
    let get = move || {
        let said = super::spoken::say(&say, &text, &lang, &voice).map_err(|e| match e {
            Trouble::Skip => "Couldn't play this voice".to_owned(),
            Trouble::Offline(e) | Trouble::Stop(e) => e,
        })?;
        let (samples, rate) = sound::decode(said.sound)?;
        Ok((samples[sound::speech(&samples, rate)].to_vec(), rate))
    };
    once(get, open, told)
}

/// Plays the first of these recordings that is there and can be read.
pub fn recorded(files: crate::sheet::Files, names: Vec<String>, open: Open, told: impl Fn(Result<bool, String>) + Send + 'static) -> Preview {
    let get = move || names.iter().find_map(|n| sound::decode(files(n)?).ok()).ok_or_else(|| "This recording can't be played".to_owned());
    once(get, open, told)
}

fn once(get: impl FnOnce() -> Result<(Vec<f32>, u32), String> + Send + 'static, open: Open, told: impl Fn(Result<bool, String>) + Send + 'static) -> Preview {
    let ends = Arc::new(AtomicBool::new(false));
    let end = ends.clone();
    thread::spawn(move || {
        let play = || -> Result<(), String> {
            let (samples, rate) = get()?;
            // The device says how fast it wants them only once it is open.
            let shared = Arc::new((Mutex::new((Vec::<f32>::new(), 0)), AtomicBool::new(false)));
            let (heard, stop) = (shared.clone(), end.clone());
            let fill: Fill = Box::new(move |out| {
                let mut s = heard.0.lock().unwrap_or_else(|e| e.into_inner());
                let from = s.1;
                for (i, o) in out.iter_mut().enumerate() {
                    *o = if stop.load(Ordering::Relaxed) { 0.0 } else { s.0.get(from + i).copied().unwrap_or(0.0) };
                }
                if !s.0.is_empty() {
                    s.1 += out.len();
                }
            });
            let failed = shared.clone();
            let (device, _stream) = open(fill, Box::new(move |_| failed.1.store(true, Ordering::Relaxed)))?;
            let mut samples = sound::resample(&samples, rate, device);
            sound::fade_edges(&mut samples, device);
            let all = samples.len();
            if end.load(Ordering::Relaxed) {
                return Ok(());
            }
            shared.0.lock().unwrap_or_else(|e| e.into_inner()).0 = samples;
            told(Ok(true));
            while !end.load(Ordering::Relaxed) && !shared.1.load(Ordering::Relaxed) && shared.0.lock().unwrap_or_else(|e| e.into_inner()).1 < all + device as usize / 5 {
                thread::sleep(Duration::from_millis(30));
            }
            Ok(())
        };
        let done = play();
        if !end.load(Ordering::Relaxed) {
            told(done.map(|()| false));
        }
    });
    Preview(ends)
}

/// The system's own sound device.
pub fn device() -> Open {
    Box::new(|fill, failed| {
        // Not every system lets a stream move between threads: it stays in the one that made it.
        let (told, tell) = mpsc::channel();
        let (stop, stopped) = mpsc::channel::<()>();
        let run = move || match stream(fill, failed) {
            Ok((rate, stream)) => {
                let _ = told.send(Ok(rate));
                let _ = stopped.recv();
                drop(stream);
            }
            Err(e) => drop(told.send(Err(e))),
        };
        thread::Builder::new().name("sound".into()).spawn(run).map_err(|e| e.to_string())?;
        let rate = tell.recv().map_err(|_| "No sound device answers".to_owned())??;
        Ok((rate, Box::new(stop) as Box<dyn Send>))
    })
}

fn stream(fill: Fill, failed: Failed) -> Result<(u32, cpal::Stream), String> {
    let device = cpal::default_host().default_output_device().ok_or("There is no sound device")?;
    let config = device.default_output_config().map_err(|e| format!("The sound device can't be used: {e}"))?;
    let (format, config) = (config.sample_format(), config.config());
    fn build<T: cpal::SizedSample + cpal::FromSample<f32>>(device: &cpal::Device, config: &cpal::StreamConfig, mut fill: Fill, failed: Failed) -> Result<cpal::Stream, cpal::Error> {
        let (channels, mut one) = (config.channels.max(1) as usize, Vec::new());
        let play = move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
            one.resize(out.len() / channels, 0.0f32);
            fill(&mut one);
            for (frame, &s) in out.chunks_exact_mut(channels).zip(&one) {
                frame.fill(T::from_sample(s));
            }
        };
        let lost = move |e: cpal::Error| {
            // A hiccup is no reason to stop.
            if !matches!(e.kind(), cpal::ErrorKind::Xrun) {
                failed(format!("The sound device stopped: {e}"));
            }
        };
        device.build_output_stream(config.clone(), play, lost, None)
    }
    let made = match format {
        cpal::SampleFormat::F32 => build::<f32>(&device, &config, fill, failed),
        cpal::SampleFormat::I32 => build::<i32>(&device, &config, fill, failed),
        cpal::SampleFormat::U8 => build::<u8>(&device, &config, fill, failed),
        _ => build::<i16>(&device, &config, fill, failed),
    };
    let stream = made.map_err(|e| format!("The sound device can't be used: {e}"))?;
    stream.play().map_err(|e| format!("The sound device can't be used: {e}"))?;
    Ok((config.sample_rate, stream))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleep_fade_is_continuous_across_buffers_and_ends_in_silence() {
        for (seconds, span) in [(60, 20), (300, 100), (1800, 600), (3600, 900), (28800, 900)] {
            let mut fade = SleepFade::new(true);
            let mut audio = vec![1.; seconds * 10];
            for (i, chunk) in audio.chunks_mut(37).enumerate() {
                fade.apply(chunk, Some(seconds * 10 - i * 37), 10, false);
            }
            let start = (seconds - span) * 10;
            assert!(audio[..start].iter().all(|&x| x == 1.));
            assert!(audio.windows(2).all(|x| x[1] <= x[0] && x[1] >= 0.));
            assert_eq!(audio[start + span * 5 - 1], 0.75f32.powi(3));
            assert_eq!(audio.last(), Some(&0.));
        }
    }

    #[test]
    fn chapter_fade_waits_for_the_boundary_and_rescheduling_does_not_jump() {
        let mut fade = SleepFade::new(true);
        let mut audio = [1.; 100];
        fade.apply(&mut audio, None, 100, true);
        assert_eq!(audio, [1.; 100]);
        fade.apply(&mut audio, Some(200), 100, true);
        assert!(audio[0] > 0.999 && audio[99] < 0.5);
        for enabled in [true, false] {
            let mut resumed = SleepFade { gain: audio[99], ..SleepFade::new(enabled) };
            let mut out = [1.; 210];
            resumed.apply(&mut out, Some(6000), 100, false);
            assert!(out[0] > audio[99] && out[0] - audio[99] < 0.01);
            assert_eq!(out[209], 1.);
        }
    }

    #[test]
    fn buffered_seek_and_sleep_leave_the_source_intact() {
        let player = Player::new(Arc::new(|_, _, _| unreachable!()), Box::new(|_, _| Ok((1000, Box::new(())))),
            Pace { rate: 1., sentence_gap: 0.15, paragraph_gap: 0.3 }, HashMap::new(), false).unwrap();
        player.change(|s| {
            s.lines = [0, 0, 1].map(|i| Arc::new(Line::plain(i, 0, "one two", "en"))).into();
            s.next = 3;
            s.whole = true;
            s.playing = true;
            let clip = Arc::new(Clip { samples: vec![1.; 1000], rate: 1000, words: vec![(0., 0..3), (0.5, 4..7)] });
            for line in 0..3 {
                s.chunks.push_back(Chunk { line, clip: clip.clone(), samples: clip.samples.clone(), gap: 20, start: 0. });
            }
        });
        player.go_word(1, 4);
        player.sleep(None, Some(0), true);
        player.change(|s| {
            let mut out = [0.; 100];
            s.fill(&mut out);
            assert_eq!((s.turn, s.chunks.len(), s.pos), (0, 2, 620));
            assert!(out[10] > out[99] && out[10] > 0.99);
            assert_eq!(s.chunks[0].samples[10], 1.);
        });
        player.sleep(None, None, false);
        player.go(1, 0.75);
        player.change(|s| {
            let mut out = [0.; 100];
            s.fill(&mut out);
            assert_eq!(out[99], 1.);
            assert_eq!(s.pos, 870);
        });
        player.sleep(None, Some(0), false);
        player.change(|s| {
            let mut out = [0.; 200];
            s.fill(&mut out);
            assert_eq!(out[149], 1.);
            assert_eq!(out[150], 0.);
            assert_eq!(s.chunks[0].line, 2);
        });
        assert!(player.now().unwrap().done);
        player.sleep(Some(Instant::now()), None, true);
        player.change(|s| {
            let mut out = [1.; 100];
            s.fill(&mut out);
            assert_eq!(out, [0.; 100]);
        });
        player.sleep(None, None, true);
        player.change(|s| {
            let mut out = [0.; 100];
            s.fill(&mut out);
            assert_eq!(out[99], 1.);
        });
    }
}

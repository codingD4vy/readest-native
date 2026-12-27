//! Plays recordings of hours, piece by piece: a thread gets the next minute ready, the sound device takes it from there.

use crate::speech::{player::{Fill, Open}, sound};
use std::{collections::VecDeque, sync::{Arc, Condvar, Mutex, MutexGuard}, thread, time::Duration};
use symphonia::core::{
    codecs::audio::{AudioDecoder, AudioDecoderOptions}, formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType, probe::Hint},
    io::{MediaSource, MediaSourceStream}, meta::MetadataOptions, units::{Time, TimeBase},
};

/// So much is got ready ahead, in seconds as they are heard; in pieces of so much, the first of them small to be there soon.
const AHEAD: f32 = 30.0;
const PIECE: f64 = 8.0;
const FIRST: f64 = 1.0;
/// It tries once more so long after something went wrong.
const AGAIN: Duration = Duration::from_secs(3);

/// A file of the recording: where it begins in the whole, how long it is, and how its name ends.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub start: f64,
    pub duration: f64,
    pub ending: String,
}

/// Opens one of the files.
pub type Files = Arc<dyn Fn(usize) -> Result<Box<dyn MediaSource>, String> + Send + Sync>;

/// One that is taken apart: its files, and what opens them.
pub struct Recording {
    pub tracks: Vec<Track>,
    pub files: Files,
}

impl PartialEq for Recording {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.files, &other.files)
    }
}

impl std::fmt::Debug for Recording {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.tracks.fmt(f)
    }
}

/// Gives parts of a recording: one that begins where the last ended goes on from there without a seam.
#[derive(Default)]
pub struct Cutter(Option<(Arc<Recording>, usize, Reel, f64)>);

impl Cutter {
    pub fn cut(&mut self, of: &Arc<Recording>, from: f64, to: f64) -> Result<(Vec<f32>, u32), String> {
        let (mut out, mut rate, mut at) = (Vec::new(), 0, from);
        for (i, t) in of.tracks.iter().enumerate().filter(|(_, t)| t.start < to && t.start + t.duration > from) {
            let end = to.min(t.start + t.duration);
            let same = self.0.take().filter(|h| Arc::ptr_eq(&h.0, of) && h.1 == i);
            let goes_on = same.as_ref().is_some_and(|h| (h.3 - at).abs() < 0.001);
            let mut reel = match same { Some(h) => h.2, None => Reel::open((of.files)(i)?, &t.ending)? };
            if !goes_on {
                reel.seek((at - t.start).max(0.0))?;
            }
            let some = reel.until(end - t.start);
            if rate == 0 { rate = reel.rate }
            out.extend(if reel.rate == rate { some } else { sound::resample(&some, reel.rate, rate) });
            self.0 = Some((of.clone(), i, reel, end));
            at = end;
        }
        if out.is_empty() { Err("There is nothing to hear here".into()) } else { Ok((out, rate)) }
    }
}

struct Piece {
    samples: Vec<f32>,
    /// What of the recording it is.
    at: f64,
    lasts: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Now {
    pub at: f64,
    /// Up to where it is ready.
    pub ready: f64,
    pub playing: bool,
    /// It should play, but the sound isn't there yet.
    pub waits: bool,
    pub done: bool,
    pub trouble: Option<String>,
}

struct State {
    pieces: VecDeque<Piece>,
    pos: usize,
    at: f64,
    playing: bool,
    rate: f32,
    device: u32,
    /// Counts up when what was got ready is no longer wanted.
    turn: u64,
    whole: bool,
    trouble: Option<String>,
    quit: bool,
}

impl State {
    fn wants(&self) -> bool {
        let ahead = self.pieces.iter().map(|p| p.samples.len()).sum::<usize>().saturating_sub(self.pos) as f32 / self.device.max(1) as f32;
        !self.whole && self.trouble.is_none() && self.device > 0 && ahead < AHEAD
    }

    fn fill(&mut self, out: &mut [f32]) {
        out.fill(0.0);
        let mut done = 0;
        while self.playing && done < out.len() {
            let Some(piece) = self.pieces.front() else { break };
            let n = (piece.samples.len() - self.pos).min(out.len() - done);
            out[done..done + n].copy_from_slice(&piece.samples[self.pos..self.pos + n]);
            (self.pos, done) = (self.pos + n, done + n);
            self.at = piece.at + piece.lasts * self.pos as f64 / piece.samples.len().max(1) as f64;
            if self.pos >= piece.samples.len() {
                self.pieces.pop_front();
                self.pos = 0;
            }
        }
    }

    fn aim(&mut self, at: f64) {
        self.pieces.clear();
        (self.pos, self.at, self.whole, self.trouble) = (0, at, false, None);
        self.turn += 1;
    }
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Plays until it is dropped.
pub struct Player {
    shared: Arc<Shared>,
    all: f64,
    _device: Box<dyn Send>,
}

impl Player {
    pub fn new(tracks: Vec<Track>, files: Files, open: Open, at: f64) -> Result<Self, String> {
        let all = tracks.iter().map(|t| t.duration).sum();
        let shared = Arc::new(Shared {
            state: Mutex::new(State { pieces: VecDeque::new(), pos: 0, at, playing: true, rate: 1.0, device: 0, turn: 0, whole: false, trouble: None, quit: false }),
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
        thread::Builder::new().name("audiobook".into()).spawn(move || work(&worker, &tracks, &files)).map_err(|e| e.to_string())?;
        Ok(Self { shared, all, _device: device })
    }

    fn change(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.shared.lock());
        self.shared.changed.notify_one();
    }

    pub fn play(&self, on: bool) {
        self.change(|s| {
            s.playing = on;
            if on && s.trouble.is_some() {
                s.aim(s.at);
            }
        });
    }

    pub fn seek(&self, to: f64) {
        self.change(|s| s.aim(to.clamp(0.0, self.all)));
    }

    pub fn rate(&self, rate: f32) {
        self.change(|s| {
            s.rate = rate;
            s.aim(s.at);
        });
    }

    pub fn now(&self) -> Now {
        let s = self.shared.lock();
        let out = s.pieces.is_empty();
        Now {
            at: s.at, ready: s.pieces.back().map_or(s.at, |p| p.at + p.lasts), playing: s.playing, done: out && s.whole,
            waits: s.playing && out && !s.whole && s.trouble.is_none(), trouble: s.trouble.clone(),
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.change(|s| (s.quit, s.playing) = (true, false));
    }
}

/// A file that is read on and on.
pub(crate) struct Reel {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    id: u32,
    base: Option<TimeBase>,
    /// What is read of it but not heard yet: from when on, and how many samples a second it has.
    some: Vec<f32>,
    at: Option<f64>,
    rate: u32,
    /// Nothing of before this is wanted.
    from: f64,
}

impl Reel {
    pub fn open(file: Box<dyn MediaSource>, ending: &str) -> Result<Self, String> {
        let bad = |e| format!("This audio file can't be played: {e}");
        let mut hint = Hint::new();
        hint.with_extension(ending);
        let format = symphonia::default::get_probe().probe(&hint, MediaSourceStream::new(file, Default::default()), FormatOptions::default(), MetadataOptions::default()).map_err(bad)?;
        let track = format.default_track(TrackType::Audio).ok_or("There is no sound in this file")?;
        let (id, base) = (track.id, track.time_base);
        let params = track.codec_params.as_ref().and_then(|c| c.audio()).ok_or("There is no sound in this file")?.clone();
        let decoder = symphonia::default::get_codecs().make_audio_decoder(&params, &AudioDecoderOptions::default()).map_err(bad)?;
        Ok(Self { format, decoder, id, base, some: Vec::new(), at: None, rate: params.sample_rate.unwrap_or(44_100), from: 0.0 })
    }

    fn seek(&mut self, to: f64) -> Result<(), String> {
        (self.some, self.at, self.from) = (Vec::new(), None, to);
        let time = Time::try_from_secs_f64(to.max(0.0)).ok_or("There is no such place")?;
        // Exact enough, and it doesn't read all that comes before.
        self.format.seek(SeekMode::Coarse, SeekTo::Time { time, track_id: Some(self.id) }).map_err(|e| format!("This place can't be found: {e}"))?;
        self.decoder.reset();
        Ok(())
    }

    /// How long it is.
    pub fn lasts(&mut self) -> Option<f64> {
        let track = self.format.tracks().iter().find(|t| t.id == self.id)?;
        if let (Some(base), Some(frames)) = (self.base, track.num_frames) {
            return base.calc_time(symphonia::core::units::Timestamp::new(frames as i64)).map(|t| t.as_nanos() as f64 / 1e9);
        }
        // It doesn't say: all of it is gone through.
        let mut last = None;
        while let Ok(Some(p)) = self.format.next_packet() { last = Some(p.pts) }
        self.base?.calc_time(last?).map(|t| t.as_nanos() as f64 / 1e9)
    }

    /// On to about this second: to where it is quiet near it.
    fn until(&mut self, to: f64) -> Vec<f32> {
        const NEAR: f64 = 0.15;
        let at = self.at.unwrap_or(self.from);
        self.fill(to + NEAR - at);
        let at = self.at.unwrap_or(at);
        let place = |s: f64| ((s - at).max(0.0) * self.rate as f64) as usize;
        let (a, b) = (place(to - NEAR).min(self.some.len()), place(to + NEAR).min(self.some.len()));
        let cut = a + quiet_in(&self.some[a..b], self.rate, 0);
        let rest = self.some.split_off(cut);
        self.at = Some(at + cut as f64 / self.rate as f64);
        std::mem::replace(&mut self.some, rest)
    }

    /// The next piece, when it begins and whether it is the last. It ends where it is quiet, so that nothing is heard of the cut.
    fn next(&mut self, seconds: f64) -> (Vec<f32>, f64, bool) {
        let ends = self.fill(seconds);
        let cut = if ends { self.some.len() } else { quiet(&self.some, self.rate) };
        let rest = self.some.split_off(cut);
        let at = self.at.unwrap_or(0.0);
        self.at = Some(at + cut as f64 / self.rate as f64);
        (std::mem::replace(&mut self.some, rest), at, ends)
    }

    /// Reads on until there is so much. True at its end.
    fn fill(&mut self, seconds: f64) -> bool {
        let mut ends = false;
        let mut one = Vec::new();
        while (self.some.len() as f64) < seconds * self.rate as f64 {
            let Ok(Some(packet)) = self.format.next_packet() else {
                ends = true;
                break;
            };
            if packet.track_id != self.id {
                continue;
            }
            let Ok(sound) = self.decoder.decode(&packet) else { continue };
            let begins = self.base.and_then(|b| b.calc_time(packet.pts)).map_or(0.0, |t| t.as_nanos() as f64 / 1e9);
            self.rate = sound.spec().rate();
            let channels = sound.spec().channels().count().max(1);
            one.resize(sound.samples_interleaved(), 0.0f32);
            sound.copy_to_slice_interleaved(&mut one);
            let early = if self.at.is_none() { ((self.from - begins).max(0.0) * self.rate as f64) as usize } else { 0 };
            if early >= one.len() / channels {
                continue;
            }
            self.at.get_or_insert(begins + early as f64 / self.rate as f64);
            self.some.extend(one.chunks_exact(channels).skip(early).map(|c| c.iter().sum::<f32>() / channels as f32));
        }
        ends
    }
}

/// The quietest hundredth of a second in the last half.
fn quiet(samples: &[f32], rate: u32) -> usize {
    quiet_in(samples, rate, samples.len() / 2)
}

fn quiet_in(samples: &[f32], rate: u32, from: usize) -> usize {
    let step = (rate as usize / 100).max(1);
    let loud = |i: &usize| samples[*i..(*i + step).min(samples.len())].iter().map(|s| s * s).sum::<f32>();
    (from..samples.len().saturating_sub(step)).step_by(step).min_by(|a, b| loud(a).total_cmp(&loud(b))).map_or(samples.len(), |i| i + step / 2)
}

fn work(shared: &Shared, tracks: &[Track], files: &Files) {
    let mut reel: Option<(usize, Reel)> = None;
    let (mut turn, mut tried) = (u64::MAX, None::<f64>);
    loop {
        let mut s = shared.lock();
        while !s.quit && !(s.wants() || s.turn != turn && s.trouble.is_none()) {
            s = shared.changed.wait(s).unwrap_or_else(|e| e.into_inner());
        }
        if s.quit {
            return;
        }
        let (now, at, rate, device) = (s.turn, s.at, s.rate, s.device);
        let first = s.pieces.is_empty();
        drop(s);
        let mut get = || -> Result<Option<(Vec<f32>, f64, f64)>, String> {
            if now != turn {
                let here = tracks.iter().rposition(|t| t.start <= at).unwrap_or(0);
                if reel.as_ref().is_none_or(|r| r.0 != here) {
                    reel = None;
                    reel = Some((here, Reel::open(files(here)?, &tracks[here].ending)?));
                }
                let within = at - tracks[here].start;
                if within < tracks[here].duration || here + 1 < tracks.len() {
                    reel.as_mut().expect("just opened").1.seek(within)?;
                } else {
                    return Ok(None);
                }
                turn = now;
            }
            let Some((i, r)) = &mut reel else { return Ok(None) };
            let (samples, from, ends) = r.next(if first { FIRST } else { PIECE });
            let (i, lasts) = (*i, samples.len() as f64 / r.rate as f64);
            let from = tracks[i].start + from;
            // A line that breaks looks like the end.
            if ends && from + lasts < tracks[i].start + tracks[i].duration * 0.98 - 5.0 {
                return Err("The audiobook breaks off here".into());
            }
            let sound = sound::resample(&sound::stretch(&samples, r.rate, rate), r.rate, device);
            if ends {
                if i + 1 == tracks.len() {
                    reel = None;
                } else {
                    reel = Some((i + 1, Reel::open(files(i + 1)?, &tracks[i + 1].ending)?));
                }
            }
            Ok(Some((sound, from, lasts)))
        };
        let got = get();
        let mut s = shared.lock();
        if s.turn != now {
            continue;
        }
        match got {
            Ok(Some((samples, at, lasts))) => {
                if !samples.is_empty() {
                    s.pieces.push_back(Piece { samples, at, lasts });
                }
                s.whole = reel.is_none();
            }
            Ok(None) => (s.whole, turn) = (true, now),
            Err(e) => {
                reel = None;
                // What was ready is heard first; then it goes on from there.
                let at = s.pieces.back().map_or(s.at, |p| p.at + p.lasts);
                if tried.is_none_or(|t| (t - at).abs() >= 30.0) {
                    tried = Some(at);
                    turn = u64::MAX;
                    let (mut s, _) = shared.changed.wait_timeout_while(s, AGAIN, |s| !s.quit && s.turn == now).unwrap_or_else(|e| e.into_inner());
                    if s.turn == now {
                        let at = s.at;
                        s.aim(at);
                    }
                } else {
                    (s.trouble, s.playing) = (Some(e), false);
                }
            }
        }
    }
}

#[test]
fn it_plays_on_from_file_to_file() {
    // Two seconds of a tone, twice.
    let wav = |tone: i16| {
        let data: Vec<u8> = (0..16_000).flat_map(|_| tone.to_le_bytes()).collect();
        let head = [&b"RIFF"[..], &(36 + data.len() as u32).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &1u16.to_le_bytes(), &1u16.to_le_bytes(), &8000u32.to_le_bytes(), &16000u32.to_le_bytes(), &2u16.to_le_bytes(), &16u16.to_le_bytes(), b"data", &(data.len() as u32).to_le_bytes()].concat();
        [head, data].concat()
    };
    let files: Files = Arc::new(move |i| Ok(Box::new(std::io::Cursor::new(wav([8000, 16000][i]))) as Box<dyn MediaSource>));
    let track = |start| Track { start, duration: 2.0, ending: "wav".into() };
    let heard = Arc::new(Mutex::new(None::<Fill>));
    let ear = heard.clone();
    let open: Open = Box::new(move |fill, _| {
        *ear.lock().unwrap() = Some(fill);
        Ok((8000, Box::new(()) as Box<dyn Send>))
    });
    let player = Player::new(vec![track(0.0), track(2.0)], files, open, 1.0).unwrap();
    let listen = |samples: usize| {
        let mut out = vec![0.0; samples];
        for _ in 0..200 {
            if player.shared.lock().pieces.iter().map(|p| p.samples.len()).sum::<usize>() >= samples || player.now().ready >= 3.99 { break }
            thread::sleep(Duration::from_millis(10));
        }
        heard.lock().unwrap().as_mut().unwrap()(&mut out);
        out
    };
    let out = listen(16_000);
    assert!((out[4000] - 0.244).abs() < 0.01 && (out[12_000] - 0.488).abs() < 0.01, "{} {}", out[4000], out[12_000]);
    assert!((player.now().at - 3.0).abs() < 0.1, "{:?}", player.now());
    player.seek(3.5);
    let out = listen(8000);
    assert!(out[3000] > 0.4 && out[5000] == 0.0);
    assert!(player.now().done, "{:?}", player.now());
}

//! From a voice's sound to what is played: without the silence around the words, and as fast as wanted.

use std::io::Cursor;
use symphonia::core::{
    codecs::audio::AudioDecoderOptions, errors::Error, formats::{FormatOptions, SeekMode, SeekTo, TrackType, probe::Hint},
    io::MediaSourceStream, meta::MetadataOptions, units::Time,
};

/// One channel, and its samples a second.
pub fn decode(sound: Vec<u8>) -> Result<(Vec<f32>, u32), String> {
    let bad = |e: Error| format!("The voice's sound can't be read: {e}");
    let mut hint = Hint::new();
    hint.with_extension(if sound.starts_with(b"RIFF") { "wav" } else { "mp3" });
    let source = MediaSourceStream::new(Box::new(Cursor::new(sound)), Default::default());
    let mut format = symphonia::default::get_probe().probe(&hint, source, FormatOptions::default(), MetadataOptions::default()).map_err(bad)?;
    let track = format.default_track(TrackType::Audio).ok_or("The voice sent no sound")?;
    let (id, params) = (track.id, track.codec_params.as_ref().and_then(|c| c.audio()).ok_or("The voice sent no sound")?.clone());
    let mut decoder = symphonia::default::get_codecs().make_audio_decoder(&params, &AudioDecoderOptions::default()).map_err(bad)?;
    let (mut out, mut rate, mut some) = (Vec::new(), params.sample_rate.unwrap_or(24_000), Vec::new());
    // What comes after a broken end is lost, not all of it.
    while let Ok(Some(packet)) = format.next_packet() {
        if packet.track_id != id {
            continue;
        }
        let Ok(sound) = decoder.decode(&packet) else { continue };
        let channels = sound.spec().channels().count().max(1);
        rate = sound.spec().rate();
        some.resize(sound.samples_interleaved(), 0.0f32);
        sound.copy_to_slice_interleaved(&mut some);
        out.extend(some.chunks_exact(channels).map(|c| c.iter().sum::<f32>() / channels as f32));
    }
    if out.is_empty() { Err("The voice sent no sound".into()) } else { Ok((out, rate)) }
}

/// From here to there in a file, in seconds.
pub fn part(file: impl symphonia::core::io::MediaSource + 'static, path: &str, from: f64, to: f64) -> Result<(Vec<f32>, u32), String> {
    let bad = |e: Error| format!("The book's sound can't be read: {e}");
    let mut hint = Hint::new();
    if let Some((_, ending)) = path.rsplit_once('.') {
        hint.with_extension(ending);
    }
    let source = MediaSourceStream::new(Box::new(file), Default::default());
    let mut format = symphonia::default::get_probe().probe(&hint, source, FormatOptions::default(), MetadataOptions::default()).map_err(bad)?;
    let track = format.default_track(TrackType::Audio).ok_or("The book's sound is empty")?;
    let (id, params) = (track.id, track.codec_params.as_ref().and_then(|c| c.audio()).ok_or("The book's sound is empty")?.clone());
    let base = track.time_base;
    let mut decoder = symphonia::default::get_codecs().make_audio_decoder(&params, &AudioDecoderOptions::default()).map_err(bad)?;
    // A little before, as a decoder needs a moment.
    if from > 0.2 && let Some(time) = Time::try_from_secs_f64(from - 0.1) {
        format.seek(SeekMode::Accurate, SeekTo::Time { time, track_id: Some(id) }).map_err(bad)?;
        decoder.reset();
    }
    let (mut out, mut rate, mut some, mut begins) = (Vec::new(), params.sample_rate.unwrap_or(44_100), Vec::new(), None::<f64>);
    while let Ok(Some(packet)) = format.next_packet() {
        if packet.track_id != id {
            continue;
        }
        let at = base.and_then(|b| b.calc_time(packet.pts)).map_or(0.0, |t| t.as_nanos() as f64 / 1e9);
        if at >= to {
            break;
        }
        let Ok(sound) = decoder.decode(&packet) else { continue };
        begins.get_or_insert(at);
        let channels = sound.spec().channels().count().max(1);
        rate = sound.spec().rate();
        some.resize(sound.samples_interleaved(), 0.0f32);
        sound.copy_to_slice_interleaved(&mut some);
        out.extend(some.chunks_exact(channels).map(|c| c.iter().sum::<f32>() / channels as f32));
    }
    let (begins, sample) = (begins.unwrap_or(from), |s: f64| (s.max(0.0) * rate as f64) as usize);
    let (first, last) = (sample(from - begins).min(out.len()), sample(to - begins).min(out.len()));
    if first >= last { Err("The book's sound is empty".into()) } else { Ok((out[first..last].to_vec(), rate)) }
}

/// The part with speech in it, with a little silence left on both sides.
pub fn speech(samples: &[f32], rate: u32) -> std::ops::Range<usize> {
    let loud = |s: &f32| s.abs() > 0.005;
    let Some(first) = samples.iter().position(loud) else { return 0..samples.len() };
    let last = samples.iter().rposition(loud).unwrap_or(first);
    let pad = |seconds: f32| (seconds * rate as f32) as usize;
    first.saturating_sub(pad(0.02))..(last + 1 + pad(0.05)).min(samples.len())
}

/// No click where it begins and ends.
pub fn fade_edges(samples: &mut [f32], rate: u32) {
    let (n, len) = (((0.003 * rate as f32) as usize).min(samples.len() / 2), samples.len());
    for i in 0..n {
        let gain = i as f32 / n as f32;
        samples[i] *= gain;
        samples[len - 1 - i] *= gain;
    }
}

/// Faster or slower at the same pitch: whole periods of the voice are left out or said twice. This is
/// Bill Cox's Sonic, as Readest's timeStretch.ts has it.
pub fn stretch(input: &[f32], rate: u32, tempo: f32) -> Vec<f32> {
    let (shortest, longest) = (rate as usize / 400, rate as usize / 65);
    let need = 2 * longest;
    if tempo <= 0.0 || tempo == 1.0 || input.len() < need {
        return input.to_vec();
    }
    let mut samples = input.to_vec();
    samples.resize(input.len() + 2 * need, 0.0);
    let skip = (rate as usize / 4000).max(1);

    /// The best period, and how much the best and the worst differ.
    fn differs(s: &[f32], lo: usize, hi: usize) -> (usize, f32, f32) {
        let (mut best, mut min, mut max) = (0, f32::MAX, 0.0f32);
        for period in lo.max(1)..=hi {
            let diff = s[..period].iter().zip(&s[period..2 * period]).map(|(a, b)| (a - b).abs()).sum::<f32>() / period as f32;
            if diff < min {
                (min, best) = (diff, period);
            }
            max = max.max(diff);
        }
        (best, min, max)
    }
    let (mut was, mut was_min) = (0, 0.0f32);
    let mut period_at = |pos: usize| {
        let few: Vec<f32> = samples[pos..pos + need].chunks_exact(skip).map(|c| c.iter().sum::<f32>() / skip as f32).collect();
        let coarse = skip * differs(&few, shortest / skip, longest / skip).0;
        let (period, min, max) = differs(&samples[pos..], shortest.max(coarse.saturating_sub(4 * skip)), longest.min(coarse + 4 * skip));
        let keep = min != 0.0 && was != 0 && max <= min * 3.0 && min * 2.0 > was_min * 3.0;
        let chosen = if keep { was } else { period };
        (was, was_min) = (period, min);
        chosen
    };
    let mut out: Vec<f32> = Vec::with_capacity((samples.len() as f32 / tempo) as usize + need);
    let blend = |out: &mut Vec<f32>, len: usize, from: usize, to: usize| {
        out.extend((0..len).map(|t| (samples[from + t] * (len - t) as f32 + samples[to + t] * t as f32) / len as f32));
    };
    let (mut pos, mut copy, mut end) = (0, 0usize, None);
    while pos + need <= samples.len() {
        if end.is_none() && pos + need > input.len() {
            end = Some(out.len() + ((input.len().saturating_sub(pos)) as f32 / tempo).round() as usize);
        }
        if copy > 0 {
            let len = copy.min(need);
            out.extend_from_slice(&samples[pos..pos + len]);
            (pos, copy) = (pos + len, copy - len);
            continue;
        }
        let period = period_at(pos);
        let p = period as f32;
        if tempo > 1.0 {
            let len = if tempo >= 2.0 { ((p / (tempo - 1.0)) as usize).max(1) } else {
                copy = (p * (2.0 - tempo) / (tempo - 1.0)) as usize;
                period
            };
            blend(&mut out, len, pos, pos + period);
            pos += period + len;
        } else {
            let len = if tempo < 0.5 { ((p * tempo / (1.0 - tempo)) as usize).max(1) } else {
                copy = (p * (2.0 * tempo - 1.0) / (1.0 - tempo)) as usize;
                period
            };
            out.extend_from_slice(&samples[pos..pos + period]);
            blend(&mut out, len, pos + period, pos);
            pos += len;
        }
    }
    out.truncate(end.unwrap_or(usize::MAX));
    out
}

/// For a device that plays so many samples a second: a windowed sinc of 32 taps.
pub fn resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || input.is_empty() {
        return input.to_vec();
    }
    let step = from as f64 / to as f64;
    let cut = (1.0 / step).min(1.0);
    let len = (input.len() as f64 / step) as usize;
    // The same few positions between two samples come again and again.
    let gcd = |mut a: u32, mut b: u32| { while b != 0 { (a, b) = (b, a % b); } a };
    let phases = (to / gcd(from, to)) as usize;
    const HALF: i64 = 16;
    let taps: Vec<[f32; 2 * HALF as usize]> = (0..phases).map(|p| {
        let part = (p as f64 * step).fract();
        std::array::from_fn(|i| {
            let x = i as f64 - (HALF - 1) as f64 - part;
            let sinc = if x == 0.0 { 1.0 } else { (std::f64::consts::PI * x * cut).sin() / (std::f64::consts::PI * x * cut) };
            let window = (std::f64::consts::PI * x / (2.0 * HALF as f64)).cos().max(0.0).powi(2);
            (cut * sinc * window) as f32
        })
    }).collect();
    (0..len).map(|i| {
        let (at, taps) = ((i as f64 * step).floor() as i64, &taps[i % phases]);
        taps.iter().enumerate().map(|(k, t)| t * input.get((at + k as i64 - (HALF - 1)) as usize).copied().unwrap_or(0.0)).sum()
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, hz: f32, seconds: f32) -> Vec<f32> {
        (0..(rate as f32 * seconds) as usize).map(|i| (i as f32 * hz * std::f32::consts::TAU / rate as f32).sin() * 0.5).collect()
    }

    /// How often it swings a second.
    fn pitch(s: &[f32], rate: u32) -> f32 {
        s.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count() as f32 * rate as f32 / s.len() as f32
    }

    #[test]
    fn speed_changes_the_length_and_not_the_pitch() {
        let voice = tone(24_000, 150.0, 2.0);
        for tempo in [0.5, 0.8, 1.3, 2.0, 3.0] {
            let out = stretch(&voice, 24_000, tempo);
            assert!((out.len() as f32 / voice.len() as f32 - 1.0 / tempo).abs() < 0.03, "{tempo}: {}", out.len());
            assert!((pitch(&out, 24_000) - 150.0).abs() < 6.0, "{tempo}: {} Hz", pitch(&out, 24_000));
        }
    }

    #[test]
    fn another_rate_sounds_the_same() {
        for to in [44_100, 48_000, 16_000] {
            let out = resample(&tone(24_000, 440.0, 1.0), 24_000, to);
            assert!(out.len().abs_diff(to as usize) < 3 && (pitch(&out, to) - 440.0).abs() < 3.0);
            let loudest = out[1000..out.len() - 1000].iter().fold(0.0f32, |m, s| m.max(s.abs()));
            assert!((loudest - 0.5).abs() < 0.02, "{to}: {loudest}");
        }
    }

    #[test]
    fn silence_around_speech_goes() {
        let mut s = vec![0.0; 24_000];
        s.extend(tone(24_000, 200.0, 1.0));
        s.extend(vec![0.0; 48_000]);
        let part = speech(&s, 24_000);
        assert!(part.start.abs_diff(24_000 - 480) < 20 && part.end.abs_diff(48_000 + 1200) < 200, "{part:?}");
    }
}

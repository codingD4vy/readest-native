//! What each thing done in the app costs its one UI thread. With the feature `profiler`, READEST_NATIVE_DRIVE
//! takes these lines besides what times.rs opens, waits until all is still again after each, and says how long
//! the event, the drawing of a frame and any other piece of work held up the rest:
//!
//! `wheel X Y DY N` turns the wheel by DY px in each of N frames, `move X Y X Y N` moves the mouse there,
//! `drag X Y X Y N` with the button down, `click X Y [TIMES]`, `press KEY [N]`, `type TEXT`, `size W H`, `wait MS`.
//!
//! What takes longer than READEST_NATIVE_BUDGET ms (4) is marked with `!!`.

#![cfg_attr(not(feature = "profiler"), allow(dead_code, unused_imports))]

use crate::{Readest, Said, mods::mods};
use gpui::{AsyncWindowContext, Context, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, ScrollDelta, ScrollEvent, TasksIncluded, WeakEntity, Window, point, profiler, px, size};
use readest_core::library::{Book, lock};
use std::{sync::atomic::{AtomicBool, Ordering::Relaxed}, time::{Duration, Instant}};

/// Nothing was drawn for so long: it is still.
const STILL: Duration = Duration::from_millis(300);
const FRAME: Duration = Duration::from_micros(6944);

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.
}

#[cfg(feature = "profiler")]
/// The events of a line, one for each frame. None if it isn't one of these.
fn events(line: &str) -> Option<Vec<Vec<PlatformInput>>> {
    let (verb, more) = line.split_once(' ').unwrap_or((line, ""));
    let n: Vec<f32> = more.split(' ').filter_map(|n| n.parse().ok()).collect();
    let at = |i: usize| n.get(i).copied().unwrap_or(0.);
    let press = |key: &str| {
        let keystroke = Keystroke::parse_with_os(key, gpui::OperatingSystem::Linux).ok()?;
        Some(PlatformInput::KeyDown(gpui::KeyDownEvent { keystroke, is_held: false, prefer_character_input: false }))
    };
    let moved = |position: Point<Pixels>, pressed_button| PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button, modifiers: Modifiers::default() });
    let down = |position, click_count| PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Left, position, modifiers: Modifiers::default(), click_count, first_mouse: false });
    let up = |position, click_count| PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position, modifiers: Modifiers::default(), click_count });
    let way = |button| {
        let steps = at(4).max(1.);
        (1..=steps as usize).map(move |i| i as f32 / steps).map(|f| vec![moved(point(px(at(0) + (at(2) - at(0)) * f), px(at(1) + (at(3) - at(1)) * f)), button)]).collect::<Vec<_>>()
    };
    let here = point(px(at(0)), px(at(1)));
    Some(match verb {
        "wheel" => {
            let modifiers = Modifiers { control: more.ends_with("ctrl"), ..Default::default() };
            let turn = ScrollEvent { position: here, delta: ScrollDelta::Pixels(point(px(0.), px(-at(2)))), modifiers, ..Default::default() };
            (0..at(3).max(1.) as usize).map(|_| vec![PlatformInput::Scroll(turn.clone())]).collect()
        }
        "swipe" => {
            let turn = ScrollEvent { position: here, delta: ScrollDelta::Pixels(point(px(-at(2)), px(0.))), ..Default::default() };
            (0..at(3).max(1.) as usize).map(|_| vec![PlatformInput::Scroll(turn.clone())]).collect()
        }
        "move" => way(None),
        "drag" => {
            let mut all = vec![vec![moved(here, None), down(here, 1)]];
            all.extend(way(Some(MouseButton::Left)));
            all.push(vec![up(point(px(at(2)), px(at(3))), 1)]);
            all
        }
        "click" => {
            let mut all = vec![vec![moved(here, None)]];
            all.extend((1..=at(2).max(1.) as usize).map(|i| vec![down(here, i), up(here, i)]));
            all
        }
        "press" => {
            let (key, times) = more.rsplit_once(' ').and_then(|(k, n)| Some((k, n.parse().ok()?))).unwrap_or((more, 1));
            (0..times).map(|_| press(key).map(|k| vec![k])).collect::<Option<_>>()?
        }
        "type" => more.chars().map(|c| {
            let keystroke = Keystroke { key: c.to_string(), key_char: Some(c.to_string()), ..Default::default() };
            vec![PlatformInput::KeyDown(gpui::KeyDownEvent { keystroke, is_held: false, prefer_character_input: true })]
        }).collect(),
        _ => return None,
    })
}

#[cfg(feature = "profiler")]
pub fn say(text: &str) {
    #[cfg(target_os = "android")]
    log::info!("{text}");
    #[cfg(not(target_os = "android"))]
    eprintln!("{text}");
}

#[cfg(feature = "profiler")]
pub async fn step(app: &WeakEntity<Readest>, line: &str, cx: &mut AsyncWindowContext) -> gpui::Result<()> {
    profiler::set_trace_enabled(true);
    if let Some(ms) = line.strip_prefix("wait ").and_then(|n| n.parse().ok()) {
        cx.background_executor().timer(Duration::from_millis(ms)).await;
        return Ok(());
    }
    let (frames, began) = (profiler::FrameTimingCollector::new(), Instant::now());
    readest_core::timeline::begin(began, false);
    let mut act = Duration::ZERO;
    match events(line) {
        Some(all) => for (i, some) in all.into_iter().enumerate() {
            cx.background_executor().timer((FRAME * i as u32).saturating_sub(began.elapsed())).await;
            let at = Instant::now();
            for event in some {
                // Not from within the app, which gets it.
                cx.update(|window, cx| match &event {
                    // What is typed is for the field that has the focus.
                    PlatformInput::KeyDown(key) if key.prefer_character_input => drop(window.dispatch_keystroke(key.keystroke.clone(), cx)),
                    _ => drop(window.dispatch_event(event, cx)),
                })?;
            }
            act = act.max(at.elapsed());
        },
        None => {
            let at = Instant::now();
            app.update_in(cx, |this, window, cx| {
                match line.strip_prefix("size ").and_then(|s| s.split_once(' ')).and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))) {
                    Some((w, h)) => window.resize(size(px(w), px(h))),
                    None => this.drive(line, window, cx),
                }
                cx.notify();
            })?;
            act = at.elapsed();
        }
    }
    say(&account(line, frames, (began, act), STILL, std::env::var_os("READEST_NATIVE_FRAMES").is_some(), cx).await);
    Ok(())
}

/// What the frames were like since something was begun, which took so long itself: once all is still, but not before `least`.
async fn account(line: &str, mut frames: profiler::FrameTimingCollector, (began, act): (Instant, Duration), least: Duration, each: bool, cx: &mut AsyncWindowContext) -> String {
    let (mut drawn, mut shown, mut last) = (Vec::new(), Vec::new(), Instant::now());
    // When this thread was kept from going on, by whatever.
    let (mut beat, mut held) = (Instant::now(), Vec::new());
    while (last.elapsed() < STILL || began.elapsed() < least) && began.elapsed() < Duration::from_secs(20) {
        cx.background_executor().timer(Duration::from_millis(5)).await;
        if beat.elapsed() > Duration::from_millis(12) {
            held.push((ms(beat - began), ms(beat.elapsed())));
        }
        beat = Instant::now();
        for event in frames.collect_unseen() {
            match event {
                profiler::FrameEvent::Draw(d) => drawn.push(d),
                profiler::FrameEvent::Present(p) => {
                    last = p.present_end;
                    shown.push(p);
                }
            }
        }
    }
    let tasks: Vec<_> = profiler::get_current_thread_task_timings(TasksIncluded::OnlyCompleted).timings.into_iter().filter(|t| t.start >= began).collect();
    let (draw, task) = (drawn.iter().max_by_key(|d| d.draw_duration()), tasks.iter().max_by_key(|t| t.poll_duration()));
    let present = shown.iter().map(|p| p.present_duration()).max().unwrap_or_default();
    let budget = std::env::var("READEST_NATIVE_BUDGET").ok().and_then(|b| b.parse().ok()).unwrap_or(4.);
    let worst = [act, draw.map_or(Duration::ZERO, |d| d.draw_duration()), task.map_or(Duration::ZERO, |t| t.poll_duration())].into_iter().max().map_or(0., ms);
    let when = |p: Option<&profiler::PresentTiming>| p.map_or(0., |p| ms(p.present_end - began));
    let mut out = format!(
        "{} {line:<34} event {:5.1} | first {:6.1} last {:7.1} | {:3} frames, {:3} drawn, longest {:5.1} = {:.1} render {:.1} layout {:.1} paint, sent in {:4.1} | task {:5.1} {} | in all {:6.1}",
        if worst > budget { "!!" } else { "  " }, ms(act), when(shown.first()), when(shown.last()), shown.len(), drawn.len(),
        draw.map_or(0., |d| ms(d.draw_duration())), draw.map_or(0., |d| ms(d.phases.request_layout)), draw.map_or(0., |d| ms(d.phases.prepaint)), draw.map_or(0., |d| ms(d.phases.paint)), ms(present),
        task.map_or(0., |t| ms(t.poll_duration())), task.map_or(String::new(), |t| format!("{}:{}", t.location.file().rsplit('/').next().unwrap_or_default(), t.location.line())),
        ms(drawn.iter().map(|d| d.draw_duration()).sum::<Duration>() + tasks.iter().map(|t| t.poll_duration()).sum()),
    );
    // Each of them: when it was begun and shown, and what it took.
    if each {
        let mut all = drawn.iter().peekable();
        for p in &shown {
            let d = std::iter::from_fn(|| all.next_if(|d| d.draw_end <= p.present_end)).last();
            let drawn = d.map_or("only moved".to_owned(), |d| format!("{:5.1} render {:5.1} layout {:5.1} paint", ms(d.phases.request_layout), ms(d.phases.prepaint), ms(d.phases.paint)));
            out += &format!("\n      {:7.1} to {:7.1}: {drawn}, sent in {:5.1}", ms(d.map_or(p.present_start, |d| d.draw_start) - began), ms(p.present_end - began), ms(p.present_duration()));
        }
        held.iter().for_each(|(at, long)| out += &format!("\n      {at:7.1} the thread was held for {long:5.1}"));
        for t in tasks.iter().filter(|t| ms(t.poll_duration()) > 0.5) {
            out += &format!("\n      {:7.1} task {:5.1} {}:{}", ms(t.start - began), ms(t.poll_duration()), t.location.file().rsplit("/src/").next().unwrap_or_default(), t.location.line());
        }
    }
    out
}

/// Notes down until when it was there.
pub struct Until(&'static str, Instant);

impl Drop for Until {
    fn drop(&mut self) {
        readest_core::timeline::did(format_args!("{}", self.0), self.1);
    }
}

impl Readest {
    /// If the reader wants that: copies what took how long as a book opens. There is nothing in it of what is read.
    pub fn report(&mut self, book: &Book, window: &mut Window, cx: &mut Context<Self>) -> Option<Until> {
        static FIRST: AtomicBool = AtomicBool::new(true);
        if !mods().timing_report || readest_core::timeline::on() {
            return None;
        }
        profiler::set_trace_enabled(true);
        let (frames, began, book) = (profiler::FrameTimingCollector::new(), Instant::now(), book.clone());
        let _ = gpui::MARKS.set(|what, from| readest_core::timeline::did(format_args!("{what}"), from));
        readest_core::timeline::begin(began, true);
        cx.spawn_in(window, async move |this, cx| {
            let text = account("open", frames, (began, Duration::ZERO), Duration::from_millis(2500), true, cx).await;
            profiler::set_trace_enabled(false);
            let others = readest_core::timeline::end().join("\n");
            let _ = this.update_in(cx, |this, window, cx| {
                let (count, notes, file) = { let l = lock(&this.library); (l.books().count(), l.peek_book(&book.hash).config().booknotes.len(), l.book_path(&book)) };
                let (size, scale) = (window.viewport_size(), window.scale_factor());
                let head = format!(
                    "Readest Native {} on {}, {}. {} x {} at {scale}, {}\n{}, {:.1} MB, {notes} notes, of {count} books; {}; signed {}\n{}\n{}",
                    env!("CARGO_PKG_VERSION"), std::env::consts::OS, window.gpu_specs().map_or(String::new(), |g| g.device_name), f32::from(size.width), f32::from(size.height), if this.theme.dark { "dark" } else { "light" },
                    book.format, std::fs::metadata(file).map_or(0., |m| m.len() as f64 / 1e6), if FIRST.swap(false, Relaxed) { "the first since the start" } else { "not the first" }, if this.account.is_some() { "in" } else { "out" },
                    window.picture_uploads().map_or(String::new(), |u| u.told()), serde_json::to_string(&mods()).unwrap_or_default(),
                );
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(format!("{head}\n{text}\n{others}")));
                #[cfg(feature = "profiler")]
                say(&format!("{head}\n{text}\n{others}"));
                this.say("Timing report copied", Said::Done, cx);
            });
        }).detach();
        Some(Until("the tap itself", began))
    }
}

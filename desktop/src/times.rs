//! READEST_NATIVE_TIMES=1 prints how long the shelf and each page took to be drawn after they were asked for.

use std::{cell::Cell, sync::LazyLock, time::Instant};

static ON: LazyLock<bool> = LazyLock::new(|| std::env::var_os("READEST_NATIVE_TIMES").is_some());

thread_local! {
    static ASKED: Cell<Option<Instant>> = const { Cell::new(None) };
    static ARRIVED: Cell<bool> = const { Cell::new(false) };
}

pub fn asked() {
    if *ON {
        ASKED.set(Some(Instant::now()));
    }
}

/// The page is here, and is drawn next.
pub fn arrived() {
    ARRIVED.set(true);
}

/// A page was drawn. The one there was before doesn't count.
pub fn shown() {
    if ARRIVED.take()
        && let Some(at) = ASKED.take()
    {
        eprintln!("drawn after {:.1} ms", at.elapsed().as_secs_f64() * 1000.);
    }
}

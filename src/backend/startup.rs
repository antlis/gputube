//! One-shot startup timing markers (`GPUTUBE_TIMING=1`).
//!
//! `main` calls `begin` before anything else; the UI marks first paint, first accepted key and
//! the first usable list so a slow store can be told apart from a slow window.

use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

static START: LazyLock<Instant> = LazyLock::new(Instant::now);
static PAINT: AtomicBool = AtomicBool::new(false);
static KEYBOARD: AtomicBool = AtomicBool::new(false);
static LIST: AtomicBool = AtomicBool::new(false);

pub fn begin() {
    let start = *START;
    if crate::backend::yt::timing_on() {
        crate::backend::yt::timing("startup process start", start);
    }
}

fn mark_once(flag: &AtomicBool, what: &str) {
    if flag.swap(true, Ordering::Relaxed) {
        return;
    }
    if crate::backend::yt::timing_on() {
        crate::backend::yt::timing(&format!("startup {what}"), *START);
    }
}

pub fn first_paint() {
    mark_once(&PAINT, "first paint");
}

pub fn first_keyboard_input() {
    mark_once(&KEYBOARD, "first keyboard input");
}

pub fn first_usable_list() {
    mark_once(&LIST, "first usable list");
}

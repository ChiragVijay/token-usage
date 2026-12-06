//! Opt-in timings for finding slow frames. Run with `TOKEN_USAGE_TIMING=1` and
//! read stderr: each line names the work and how long it took.

use std::{sync::OnceLock, time::Instant};

pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("TOKEN_USAGE_TIMING").is_some_and(|value| value != "0"))
}

/// Starts a measurement, or does nothing when timings are off.
pub fn start() -> Option<Instant> {
    enabled().then(Instant::now)
}

/// Logs work that took at least `floor_ms`, so idle frames stay quiet.
pub fn finish(started: Option<Instant>, what: &str, floor_ms: f64) {
    if let Some(started) = started {
        let ms = started.elapsed().as_secs_f64() * 1000.;
        if ms >= floor_ms {
            eprintln!("[timing] {what}: {ms:.2} ms");
        }
    }
}

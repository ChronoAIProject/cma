//! Process-local worker metrics and sample timestamps.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use metrics::{Key, Level, Metadata};

pub mod diagnostic_context;
mod diagnostic_context_rules;
mod sampling;
pub mod worker;

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");

// formal: core — Read the clock once and convert the selected Unix duration to fractional seconds. | sampling::select_unix_elapsed
pub fn timestamp() -> f64 {
    timestamp_at(SystemTime::now())
}

// formal: core — Convert the elapsed time on or after the Unix epoch, and use zero before the epoch. | sampling::select_unix_elapsed
fn timestamp_at(time: SystemTime) -> f64 {
    let elapsed = time.duration_since(UNIX_EPOCH).ok();
    sampling::select_unix_elapsed(elapsed, Duration::ZERO).as_secs_f64()
}

// formal: core — Set the local sample gauge once with the selected Unix duration in fractional seconds. | sampling::select_unix_elapsed
pub fn sample() {
    sample_with_clock(SystemTime::now);
}

// formal: core — Register the static sample gauge with the active recorder before reading the clock, then set it once. | sampling::select_unix_elapsed
fn sample_with_clock(now: impl FnOnce() -> SystemTime) {
    const REGISTRATION: (&str, &str, Option<&str>) = sampling::sample_registration();
    static METADATA: Metadata<'static> = Metadata::new(REGISTRATION.1, Level::INFO, REGISTRATION.2);
    static KEY: Key = Key::from_static_name(REGISTRATION.0);

    let gauge = metrics::with_recorder(|recorder| recorder.register_gauge(&KEY, &METADATA));
    gauge.set(timestamp_at(now()));
}

#[cfg(test)]
mod sampling_tests;

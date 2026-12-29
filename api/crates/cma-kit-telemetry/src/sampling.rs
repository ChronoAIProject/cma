#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sampling_spec.rs");

// Rule — Keep a valid Unix duration exactly, or use the supplied zero when it is absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unix_elapsed_rule(elapsed, zero, result)))]
pub fn select_unix_elapsed<T: Copy>(elapsed: Option<T>, zero: T) -> T {
    elapsed.unwrap_or(zero)
}

// Rule — Identify the sample gauge by its exact name, target and present module path.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sample_registration_rule(result)))]
pub const fn sample_registration() -> (&'static str, &'static str, Option<&'static str>) {
    (
        "cma_telemetry_sample_timestamp_seconds",
        "cma::telemetry",
        Some("cma::telemetry"),
    )
}

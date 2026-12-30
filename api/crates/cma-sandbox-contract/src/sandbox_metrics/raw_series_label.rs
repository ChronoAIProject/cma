#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("raw_series_label_spec.rs");

// Rule — Return the candidate value exactly when its key equals the requested label.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures raw_series_label_value(key, candidate, result)))]
pub fn exact_label_value<'a>(key: &str, candidate: Option<(&str, &'a str)>) -> Option<&'a str> {
    match candidate {
        Some((name, value)) if key == name => Some(value),
        _ => None,
    }
}

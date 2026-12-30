#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("attempt_spec.rs");

// Rule — Select the original textual value only when it occurs once and is 36 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == desktop_attempt_text_rule(first, repeated)))]
pub fn desktop_attempt_text(first: Option<&str>, repeated: bool) -> Option<&str> {
    match first {
        Some(text) if !repeated && text.as_bytes().len() == 36 => Some(text),
        _ => None,
    }
}

// Rule — Return the parsed value only when its version is four.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == desktop_attempt_value_rule(attempt, version)))]
pub fn desktop_attempt_value<T>(attempt: T, version: usize) -> Option<T> {
    if version == 4 {
        Some(attempt)
    } else {
        None
    }
}

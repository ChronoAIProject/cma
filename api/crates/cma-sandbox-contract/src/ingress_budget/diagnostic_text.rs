//! Count diagnostic bytes before allocating and bound writes to the admitted buffer.

use std::fmt;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("diagnostic_text_spec.rs");

/// Count the bytes a formatting pass supplies to its writer.
// formal: core — Count the bytes from each formatter write with exact checked addition. | Formatter callback | The counting writer observes each supplied string without allocating a buffer. | ingress_budget::diagnostic_text::add_text_bytes
pub fn measure(detail: fmt::Arguments<'_>) -> Result<usize, fmt::Error> {
    let mut length = Length(0);
    fmt::write(&mut length, detail)?;
    Ok(length.0)
}

/// Write a previously admitted diagnostic without growing its buffer.
// formal: core — Reserve the caller's measured capacity and apply the exact remaining-capacity check. | Formatter callback | Each write gets the actual buffer length and capacity before appending. | ingress_budget::diagnostic_text::text_chunk_fits
pub fn format_within_capacity(
    detail: fmt::Arguments<'_>,
    capacity: usize,
) -> Result<String, fmt::Error> {
    let mut output = FixedText(String::with_capacity(capacity));
    fmt::write(&mut output, detail)?;
    Ok(output.0)
}

struct Length(usize);

impl fmt::Write for Length {
    // formal: core — Store the new byte count only when it fits in usize. | ingress_budget::diagnostic_text::add_text_bytes
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.0 = add_text_bytes(self.0, text.len()).ok_or(fmt::Error)?;
        Ok(())
    }
}

struct FixedText(String);

impl fmt::Write for FixedText {
    // formal: core — Refuse any chunk that would exceed the actual remaining capacity. | ingress_budget::diagnostic_text::text_chunk_fits
    fn write_str(&mut self, text: &str) -> fmt::Result {
        if !text_chunk_fits(self.0.len(), self.0.capacity(), text.len()) {
            return Err(fmt::Error);
        }
        self.0.push_str(text);
        Ok(())
    }
}

// Rule — Add each diagnostic chunk exactly or reject overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    diagnostic_count_rule(current, chunk, result)
))]
pub fn add_text_bytes(current: usize, chunk: usize) -> Option<usize> {
    current.checked_add(chunk)
}

// Rule — Accept a diagnostic chunk exactly when the new length fits the capacity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    diagnostic_fit_rule(length, capacity, chunk, result)
))]
pub fn text_chunk_fits(length: usize, capacity: usize, chunk: usize) -> bool {
    length <= capacity && chunk <= capacity - length
}

// Rule — Return the exact formatted diagnostic or an empty string if formatting refused it.
#[cfg_attr(verus_keep_ghost, verus_spec(text => ensures diagnostic_or_empty_rule(&formatted, &text)))]
pub fn diagnostic_or_empty<Error>(formatted: Result<String, Error>) -> String {
    match formatted {
        Ok(text) => text,
        Err(_) => String::new(),
    }
}

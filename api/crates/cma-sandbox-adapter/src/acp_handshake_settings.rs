//! Decide whether local settings can be passed to ACP initialization.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_handshake_settings_spec.rs");

/// Check a working directory or a named permission mode against its own grammar.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures handshake_text_rule(text, directory, allowed)))]
pub fn handshake_text_allowed(text: &str, directory: bool) -> bool {
    let length = text.as_bytes().len();
    let limit = if directory { 4_096 } else { 128 };
    if length == 0 || length > limit {
        return false;
    }
    let mut first = true;
    let mut trailing_space = false;
    let mut scalars = text.chars();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 < length <= limit,
            limit == if directory { 4_096usize } else { 128usize },
            length == text.spec_bytes().len(),
            handshake_text_prefix(text@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars),
                directory, first, trailing_space),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars).len(),
    ))]
    loop {
        let Some(scalar) = scalars.next() else {
            return !trailing_space;
        };
        // Unicode General Category Cc has exactly the C0 and C1 ranges.
        if matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}') {
            return false;
        }
        trailing_space = !directory && scalar.is_whitespace();
        if first && ((directory && scalar != '/') || trailing_space) {
            return false;
        }
        first = false;
    }
}

/// Validate settings and bind any recovered sequence to a refresh without a pending prompt.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures handshake_settings_rule(
    cwd, mode, recovered_sequence, has_refresh, has_prompt, allowed
)))]
pub fn handshake_settings_allowed(
    cwd: &str,
    mode: Option<&str>,
    recovered_sequence: Option<u64>,
    has_refresh: bool,
    has_prompt: bool,
) -> bool {
    let mode_allowed = match mode {
        None => true,
        Some(mode) => handshake_text_allowed(mode, false),
    };
    if !handshake_text_allowed(cwd, true) || !mode_allowed {
        return false;
    }
    match recovered_sequence {
        None => true,
        Some(sequence) => sequence != 0 && has_refresh && !has_prompt,
    }
}

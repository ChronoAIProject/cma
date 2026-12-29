#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("bounded_text_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bounded_text_rule(value@, max, result)))]
pub fn bounded_text(value: &str, max: usize) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() > max {
        return false;
    }
    let mut nonblank = false;
    let mut has_control = false;
    let characters = value.chars();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        scalars =>
        invariant text_prefix(value@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter), nonblank, has_control),
        ensures
            nonblank == has_nonblank(value@, value@.len() as int),
            has_control == has_text_control(value@, value@.len() as int),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter).len()
    ))]
    for scalar in characters {
        nonblank = nonblank || !scalar.is_whitespace();
        has_control |= matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}');
    }
    nonblank && !has_control
}

use super::{DESKTOP_STATE_FAILED, DESKTOP_STATE_STARTING};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("desktop_header_spec.rs");

// Rule — Pass through the first value only when there is no second value.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == desktop_header_single_rule(first, repeated)))]
pub fn desktop_header_single<T>(first: Option<T>, repeated: bool) -> Option<T> {
    if repeated {
        return None;
    }
    first
}

// Rule — Classify the complete lowercase byte tokens and return their literal state labels.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == desktop_header_state_rule(value)))]
pub fn desktop_header_classify(value: Option<&[u8]>) -> Option<&'static str> {
    let Some(bytes) = value else {
        return None;
    };
    if bytes.len() == 6
        && bytes[0] == b'f'
        && bytes[1] == b'a'
        && bytes[2] == b'i'
        && bytes[3] == b'l'
        && bytes[4] == b'e'
        && bytes[5] == b'd'
    {
        Some(DESKTOP_STATE_FAILED)
    } else if bytes.len() == 8
        && bytes[0] == b's'
        && bytes[1] == b't'
        && bytes[2] == b'a'
        && bytes[3] == b'r'
        && bytes[4] == b't'
        && bytes[5] == b'i'
        && bytes[6] == b'n'
        && bytes[7] == b'g'
    {
        Some(DESKTOP_STATE_STARTING)
    } else {
        None
    }
}

// Rule — Only the exact failed state is terminal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == desktop_header_failed_rule(state)))]
pub fn desktop_header_is_failed(state: Option<&str>) -> bool {
    match state {
        Some(value) => value == DESKTOP_STATE_FAILED,
        None => false,
    }
}

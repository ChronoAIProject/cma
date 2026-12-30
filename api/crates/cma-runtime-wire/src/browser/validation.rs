use super::{BrowserFrame, BrowserObservation, BrowserState};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("validation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AddressCheck {
    Blank,
    Parse,
    Refuse,
}

// Rule — Accept the blank-page token, otherwise parse only within the address byte budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == observation_address_rule(value)))]
pub fn address_check(value: &str) -> AddressCheck {
    if value == "about:blank" {
        AddressCheck::Blank
    } else if value.as_bytes().len() <= 8192 {
        AddressCheck::Parse
    } else {
        AddressCheck::Refuse
    }
}

// Rule — Accept only a canonical HTTP or HTTPS origin with unchanged text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == browser_origin_rule(scheme, origin, address)))]
pub fn origin_matches(scheme: &str, origin: &str, address: &str) -> bool {
    (scheme == "http" || scheme == "https") && origin == address
}

// Rule — Require fixed display settings, a recognized location, and a live frame with a context.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == observation_fields_rule(value)))]
pub fn observation_fields_valid(value: &BrowserObservation) -> bool {
    value.observers <= 16
        && value.min_interval_ms == 1000
        && value.fresh_for_ms == 3000
        && value.max_frame_bytes == 262144
        && value.max_observers == 16
        && (value.location.as_str() == "Blank page"
            || value.location.as_str() == "Local page"
            || value.location.as_str() == "Web page")
        && (!matches!(value.state, BrowserState::Live)
            || (value.frame.is_some() && value.context_id.is_some()))
}

// Rule — Require a positive sequence, fixed JPEG dimensions, and bounded encoded metadata.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == observation_frame_rule(frame)))]
pub fn frame_metadata_valid(frame: &BrowserFrame) -> bool {
    frame.sequence > 0
        && frame.width == 1280
        && frame.height == 720
        && frame.media_type.as_str() == "image/jpeg"
        && frame.captured_at.as_str().as_bytes().len() <= 32
        && frame.data.as_str().as_bytes().len() <= 349528
}

// Rule — Accept only a bounded decoded buffer with the JPEG marker.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == observation_jpeg_rule(bytes@)))]
pub fn jpeg_frame_bytes_valid(bytes: &[u8]) -> bool {
    3 <= bytes.len()
        && bytes.len() <= 262144
        && bytes[0] == 255
        && bytes[1] == 216
        && bytes[2] == 255
}

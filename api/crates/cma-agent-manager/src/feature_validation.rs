//! Acceptance and refusal order for a feature switch bundle.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("feature_validation_spec.rs");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BundleStart {
    Oversized,
    Empty,
    Parse,
}

// Rule — Enforce the byte bound before permitting a trimmed-empty bundle.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bundle_start_rule(bytes, max_bytes, trimmed_empty, result)))]
pub fn bundle_start(bytes: usize, max_bytes: usize, trimmed_empty: bool) -> BundleStart {
    if bytes > max_bytes {
        BundleStart::Oversized
    } else if trimmed_empty {
        BundleStart::Empty
    } else {
        BundleStart::Parse
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum EntryRefusal {
    Unsupported,
    JsonString,
    Boolean,
    Duplicate,
}

// Rule — An unknown key wins over invalid value, which wins over duplicate name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures entry_rule(string_setting, boolean_setting, valid_value, repeated, result)))]
pub fn entry_refusal(
    string_setting: bool,
    boolean_setting: bool,
    valid_value: bool,
    repeated: bool,
) -> Option<EntryRefusal> {
    if !string_setting && !boolean_setting {
        Some(EntryRefusal::Unsupported)
    } else if !valid_value {
        if string_setting {
            Some(EntryRefusal::JsonString)
        } else {
            Some(EntryRefusal::Boolean)
        }
    } else if repeated {
        Some(EntryRefusal::Duplicate)
    } else {
        None
    }
}

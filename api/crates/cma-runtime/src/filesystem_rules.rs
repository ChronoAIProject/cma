//! Check normalized paths and descriptor observations before retained filesystem effects.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("filesystem_rules_spec.rs");

use crate::decisions::relative_path_bytes;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PathPart<'a> {
    Prefix(&'a [u8]),
    Root,
    Current,
    Parent,
    Normal(&'a [u8]),
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures observed_relative_path_rule(
    original, converted, components, allowed
)))]
pub fn observed_relative_path_allowed(
    original: &str, converted: Option<&str>, components: &[PathPart<'_>],
) -> bool {
    if converted != Some(original) || !relative_path_bytes(original.as_bytes()) {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= components@.len(),
            forall|i: int| 0 <= i < index ==> (#[trigger] components@[i]) is Normal,
        decreases components@.len() - index,
    ))]
    while index < components.len() {
        if !matches!(components[index], PathPart::Normal(_)) {
            return false;
        }
        index += 1;
    }
    true
}

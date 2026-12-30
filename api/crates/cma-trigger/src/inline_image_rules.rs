//! Inline image authority and reuse rules over borrowed draft evidence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("inline_image_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InlineImageSelection<'a> {
    pub id: &'a str,
    pub version: Option<&'a str>,
    pub reference: Option<&'a str>,
}

// Rule — Machine Included and a user-selected image cannot be combined.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inline_image_mode_result(machine_included,has_image,result)))]
pub fn inline_image_mode_allowed(machine_included: bool, has_image: bool) -> bool {
    !machine_included || !has_image
}

// Rule — Only the stored draft can supply a retained reference, and only for
// the same selected ID and optional version.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inline_image_pin_result(requested,saved,result)))]
pub fn inline_image_pin<'a>(
    requested: InlineImageSelection<'_>,
    saved: Option<InlineImageSelection<'a>>,
) -> Option<&'a str> {
    match saved {
        Some(image) if requested.id == image.id && requested.version == image.version => {
            image.reference
        }
        _ => None,
    }
}

// Rule — Retain a pinned draft only when machine mode is absent and its
// settings and image selection still agree. An omitted request reference is
// compatible with the stored pin; a supplied one must equal it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inline_image_reuse_result(requested,saved,uses_machine,settings_match,result)))]
pub fn inline_image_settings_retained(
    requested: Option<InlineImageSelection<'_>>,
    saved: Option<InlineImageSelection<'_>>,
    uses_machine: bool,
    settings_match: bool,
) -> bool {
    if uses_machine || !settings_match {
        return false;
    }
    let Some(requested) = requested else {
        return false;
    };
    let Some(reference) = inline_image_pin(requested, saved) else {
        return false;
    };
    match requested.reference {
        Some(supplied) => supplied == reference,
        None => true,
    }
}

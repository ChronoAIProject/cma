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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlineImageFailure {
    Forbidden,
    AccessDenied,
    SignInRequired,
    SelectionUnsupported,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlineImageRefusal {
    AccessDenied,
    SignInRequired,
    SelectionUnsupported,
    Unavailable,
}

// Rule — Both permission failures map to access denied. Authentication,
// unsupported selections, and provider unavailability retain distinct outcomes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inline_image_refusal_result(failure,result)))]
pub fn inline_image_refusal(failure: InlineImageFailure) -> InlineImageRefusal {
    match failure {
        InlineImageFailure::Forbidden | InlineImageFailure::AccessDenied => {
            InlineImageRefusal::AccessDenied
        }
        InlineImageFailure::SignInRequired => InlineImageRefusal::SignInRequired,
        InlineImageFailure::SelectionUnsupported => InlineImageRefusal::SelectionUnsupported,
        InlineImageFailure::Unavailable => InlineImageRefusal::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum InlineTargetPreparation<Target> {
    PassThrough,
    RefuseImageConflict,
    Materialize(Target),
}

// Rule — An existing profile target passes through. A conflicting inline
// image mode is refused before resolution; an allowed target is retained.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inline_target_preparation_result(inline,result)))]
pub fn inline_target_preparation<Target>(
    inline: Option<(Target, bool)>,
) -> InlineTargetPreparation<Target> {
    match inline {
        None => InlineTargetPreparation::PassThrough,
        Some((target, allowed)) => {
            if allowed {
                InlineTargetPreparation::Materialize(target)
            } else {
                InlineTargetPreparation::RefuseImageConflict
            }
        }
    }
}

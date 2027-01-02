//! Authority of a retained Sandbox's custom runtime image.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("custom_runtime_authority_spec.rs");

/// An explicit managed release owns its displayed image. Otherwise the recorded
/// custom image wins over the immutable profile.
#[cfg_attr(verus_keep_ghost, verus_spec(image =>
    ensures effective_image_rule(managed, effective, profile, image),
))]
pub fn effective_image<'a>(
    managed: bool,
    effective: Option<&'a str>,
    profile: Option<&'a str>,
) -> Option<&'a str> {
    match (managed, effective) {
        (true, _) => None,
        (false, Some(image)) => Some(image),
        (false, None) => profile,
    }
}

/// Inspection uses the retained binding when the applicable image authority has one.
#[cfg_attr(verus_keep_ghost, verus_spec(image =>
    ensures binding_image_rule(managed, bound, machine, effective, profile, image),
))]
pub fn binding_image<'a>(
    managed: bool,
    bound: Option<&'a str>,
    machine: Option<&'a str>,
    effective: Option<&'a str>,
    profile: Option<&'a str>,
) -> Option<&'a str> {
    match (managed, bound, machine, effective) {
        (true, Some(image), _, _) | (true, None, Some(image), _) => Some(image),
        (true, None, None, _) | (false, _, _, None) => profile,
        (false, Some(image), _, Some(_)) | (false, None, _, Some(image)) => Some(image),
    }
}

/// Only an explicitly selected profile image can grant a custom migration origin.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures custom_capture_image_rule(managed, profile, selected),
))]
pub fn custom_capture_image(managed: bool, profile: Option<&str>) -> Option<&str> {
    if managed {
        None
    } else {
        profile
    }
}

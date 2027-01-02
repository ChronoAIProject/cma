//! Authority of a retained Sandbox's custom runtime image.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("custom_runtime_authority_spec.rs");

/// Rule — Suppress managed releases and otherwise prefer the recorded custom image to the original profile.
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

/// Rule — Select the managed binding, Machine or profile, or the custom binding only with a recorded effective image.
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

/// Rule — Only an explicitly selected profile image can grant a custom migration origin.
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

// Rule — Preserve Sandbox validation, custom profile selection, Home attachment and origin validation in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires capture_origin_answers(validated, managed, profile, attachment, origin),
    ensures capture_origin_rule(validated, managed, profile, attachment, origin, invalid, result),
))]
pub fn capture_custom_origin<'a, H, O, E>(
    validated: Result<(), E>,
    managed: bool,
    profile: Option<&'a str>,
    attachment: impl FnOnce() -> Option<H>,
    origin: impl FnOnce(&'a str, H) -> Result<O, E>,
    invalid: E,
) -> Result<O, E> {
    if let Err(error) = validated {
        return Err(error);
    }
    let Some(image) = custom_capture_image(managed, profile) else {
        return Err(invalid);
    };
    let Some(home) = attachment() else {
        return Err(invalid);
    };
    origin(image, home)
}

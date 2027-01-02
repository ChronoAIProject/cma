use cma_sandbox_domain::custom_runtime_authority::*;
use vstd::prelude::*;

verus! {

pub fn check_effective_image<'a>(custom: &'a str, original: &'a str) {
    let managed = effective_image(true, Some(custom), Some(original));
    let recorded = effective_image(false, Some(custom), Some(original));
    let profile = effective_image(false, None, Some(original));
    assert(managed is None && recorded == Some(custom) && profile == Some(original)); // checks effective_image_rule with custom_runtime_authority_client::check_effective_image in custom_runtime_authority_cases::custom_image_fallback_keeps_its_authority_order
}

pub fn check_binding_image<'a>(bound: &'a str, machine: &'a str, effective: &'a str, profile: &'a str) {
    let held = binding_image(true, Some(bound), Some(machine), Some(effective), Some(profile));
    let triggered = binding_image(true, None, Some(machine), Some(effective), Some(profile));
    let managed = binding_image(true, None, None, Some(effective), Some(profile));
    let absent = binding_image(false, Some(bound), Some(machine), None, Some(profile));
    let installed = binding_image(false, Some(bound), Some(machine), Some(effective), Some(profile));
    let fallback = binding_image(false, None, Some(machine), Some(effective), Some(profile));
    assert(held == Some(bound) && triggered == Some(machine) && managed == Some(profile) && absent == Some(profile) && installed == Some(bound) && fallback == Some(effective)); // checks binding_image_rule with custom_runtime_authority_client::check_binding_image in custom_runtime_authority_cases::custom_image_fallback_keeps_its_authority_order
}

pub fn check_custom_capture_image(profile: &str) {
    let managed = custom_capture_image(true, Some(profile));
    let absent = custom_capture_image(false, None);
    let custom = custom_capture_image(false, Some(profile));
    assert(managed is None && absent is None && custom == Some(profile)); // checks custom_capture_image_rule with custom_runtime_authority_client::check_custom_capture_image in custom_runtime_authority_cases::custom_capture_requires_the_original_profile_image
}


pub fn check_capture_custom_origin<'a, H, O, E,
    A: FnOnce() -> Option<H>, F: FnOnce(&'a str, H) -> Result<O, E>,
>(
    validated: Result<(), E>, managed: bool, profile: Option<&'a str>, attachment: A, origin: F, invalid: E,
)
    requires capture_origin_answers(validated, managed, profile, attachment, origin),
{
    let ghost request = validated;
    let ghost read = attachment;
    let ghost check = origin;
    let ghost denied = invalid;
    let result = capture_custom_origin(validated, managed, profile, attachment, origin, invalid);
    let ghost exact = match request {
        Err(error) => result == Err(error),
        Ok(()) => if !managed && profile is Some {
            let image = profile.unwrap();
            exists|home: Option<H>| #[trigger] read.ensures((), home)
                && match home {
                    Some(actual) => check.ensures((image, actual), result),
                    None => result == Err(denied),
                }
        } else {
            result == Err(denied)
        },
    };
    assert(exact); // checks capture_origin_rule with custom_runtime_authority_client::check_capture_custom_origin in custom_runtime_authority_cases::capture_validates_before_reading_the_original_home
}

proof fn capture_has_one_answer<'a, H, O, E,
    A: FnOnce() -> Option<H>, F: FnOnce(&'a str, H) -> Result<O, E>,
>(
    validated: Result<(), E>, managed: bool, profile: Option<&'a str>, attachment: A, origin: F,
    invalid: E, one: Result<O, E>, two: Result<O, E>,
)
    requires
        capture_origin_answers(validated, managed, profile, attachment, origin),
        capture_origin_rule(validated, managed, profile, attachment, origin, invalid, one),
        capture_origin_rule(validated, managed, profile, attachment, origin, invalid, two),
    ensures one == two,
{
}

}

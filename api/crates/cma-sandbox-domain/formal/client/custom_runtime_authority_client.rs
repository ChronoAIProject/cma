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

}

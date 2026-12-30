use cma_trigger::inline_image_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_inline_image_mode() {
    let conflict = inline_image_mode_allowed(true,true);
    assert(!conflict); // checks inline_image_mode_result with check_inline_image_mode in inline_image_reuse_requires_unchanged_draft_settings
    let managed = inline_image_mode_allowed(true,false);
    assert(managed);
    let selected = inline_image_mode_allowed(false,true);
    assert(selected);
}

pub fn check_inline_image_pin(id: &str, pin: &str) {
    assert("v1"@ != "v2"@) by(compute);
    let requested = InlineImageSelection { id:"image", version:Some("v2"), reference:Some("request-only") };
    let saved = InlineImageSelection { id:"image", version:Some("v1"), reference:Some("stored") };
    let changed_version = inline_image_pin(requested,Some(saved));
    assert(changed_version is None); // checks inline_image_pin_result with check_inline_image_pin in inline_image_uses_only_the_saved_reference_for_the_exact_selection
    let pinned = inline_image_pin(
        InlineImageSelection { id, version:None, reference:Some("request-only") },
        Some(InlineImageSelection { id, version:None, reference:Some(pin) }),
    );
    assert(pinned is Some && pinned->0@ == pin@);
    let untrusted = inline_image_pin(InlineImageSelection { id, version:None, reference:Some(pin) },None);
    assert(untrusted is None);
}

pub fn check_inline_image_reuse(id: &str) {
    assert("saved"@ != "new"@) by(compute);
    let saved = InlineImageSelection { id, version:None, reference:Some("saved") };
    let supplied = InlineImageSelection { id, version:None, reference:Some("new") };
    let conflict = inline_image_settings_retained(Some(supplied),Some(saved),false,true);
    assert(!conflict); // checks inline_image_reuse_result with check_inline_image_reuse in inline_image_reuse_requires_unchanged_draft_settings
    let repeated = inline_image_settings_retained(Some(saved),Some(saved),false,true);
    assert(repeated);
    let edited = inline_image_settings_retained(Some(saved),Some(saved),false,false);
    assert(!edited);
    let omitted = InlineImageSelection { id, version:None, reference:None };
    let retained = inline_image_settings_retained(Some(omitted),Some(saved),false,true);
    assert(retained);
}
pub fn check_inline_image_refusal() {
    let sign_in = inline_image_refusal(InlineImageFailure::SignInRequired);
    assert(sign_in is SignInRequired); // checks inline_image_refusal_result with check_inline_image_refusal in inline_image_resolution_preserves_each_typed_refusal
    let forbidden = inline_image_refusal(InlineImageFailure::Forbidden);
    assert(forbidden is AccessDenied);
    let denied = inline_image_refusal(InlineImageFailure::AccessDenied);
    assert(denied is AccessDenied);
    let unsupported = inline_image_refusal(InlineImageFailure::SelectionUnsupported);
    assert(unsupported is SelectionUnsupported);
    let unavailable = inline_image_refusal(InlineImageFailure::Unavailable);
    assert(unavailable is Unavailable);
}

pub fn check_inline_target_preparation(target: u32) {
    let conflict = inline_target_preparation(Some((target, false)));
    assert(conflict is RefuseImageConflict); // checks inline_target_preparation_result with check_inline_target_preparation in inline_materializer_preserves_preparation_and_the_machine_profile_key
    let absent = inline_target_preparation::<u32>(None);
    assert(absent is PassThrough);
    let selected = inline_target_preparation(Some((target, true)));
    assert(selected == InlineTargetPreparation::Materialize(target));
}
}

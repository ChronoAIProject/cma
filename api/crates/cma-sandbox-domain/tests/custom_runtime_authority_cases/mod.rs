use cma_sandbox_domain::custom_runtime_authority::*;

#[test]
fn custom_image_fallback_keeps_its_authority_order() {
    let binding = Some("bound");
    let machine = Some("machine");
    let current = Some("effective");
    let profile = Some("profile");
    assert_eq!(effective_image(true, current, profile), None);
    assert_eq!(effective_image(false, current, profile), current);
    assert_eq!(effective_image(false, None, profile), profile);
    assert_eq!(
        binding_image(true, binding, machine, current, profile),
        binding
    );
    assert_eq!(
        binding_image(true, None, machine, current, profile),
        machine
    );
    assert_eq!(binding_image(true, None, None, current, profile), profile);
    assert_eq!(
        binding_image(false, binding, machine, None, profile),
        profile
    );
    assert_eq!(
        binding_image(false, binding, machine, current, profile),
        binding
    );
    assert_eq!(
        binding_image(false, None, machine, current, profile),
        current
    );
}

#[test]
fn custom_capture_requires_the_original_profile_image() {
    assert_eq!(custom_capture_image(true, Some("profile")), None);
    assert_eq!(custom_capture_image(false, None), None);
    assert_eq!(custom_capture_image(false, Some("profile")), Some("profile"));
}

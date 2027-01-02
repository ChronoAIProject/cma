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
    assert_eq!(effective_image(false, None, None), None);
    assert_eq!(binding_image(true, None, None, current, None), None);
    assert_eq!(binding_image(false, binding, machine, None, None), None);
    assert_eq!(binding_image(false, None, machine, current, None), current);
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

#[test]
fn capture_validates_before_reading_the_original_home() {
    let fail = |_, _: u32| -> Result<(&str, u32), &str> { panic!("validated an absent origin") };
    for (validation, managed, profile, error) in [
        (Err("sandbox"), false, Some("profile"), "sandbox"),
        (Ok(()), true, Some("profile"), "invalid"),
        (Ok(()), false, None, "invalid"),
    ] {
        assert_eq!(
            capture_custom_origin(validation, managed, profile, || panic!(), fail, "invalid"),
            Err(error)
        );
    }
    assert_eq!(
        capture_custom_origin(Ok(()), false, Some("profile"), || None, fail, "invalid"),
        Err("invalid")
    );
    assert_eq!(
        capture_custom_origin(
            Ok(()), false, Some("profile"), || Some(17),
            |image, home| Ok((image, home)), "invalid",
        ),
        Ok(("profile", 17))
    );
    assert_eq!(
        capture_custom_origin(
            Ok(()), false, Some("profile"), || Some(17),
            |_, _| Err::<(), _>("origin"), "invalid",
        ),
        Err("origin")
    );
}

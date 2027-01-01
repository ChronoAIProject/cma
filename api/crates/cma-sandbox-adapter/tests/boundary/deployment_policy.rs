use cma_sandbox_adapter::{deployment_policy::*, hosted_deployment};

#[test]
fn immutable_reference_accepts_only_original_name_and_digest() {
    let digest = "a".repeat(64);
    assert!(hosted_deployment::validate_runtime_image(&format!("registry:5000/path/image@sha256:{digest}")).is_ok());
    for name in ["", "/image", "name/", "a//b", "a@b", "a?b", ".name"] {
        assert!(hosted_deployment::validate_runtime_image(&format!("{name}@sha256:{digest}")).is_err(), "{name}");
    }
    assert!(hosted_deployment::validate_runtime_image(&format!("image@sha256:{}", "A".repeat(64))).is_err());
    assert!(hosted_deployment::validate_runtime_image("image@sha256:abc").is_err());
    assert_eq!(image_reference(None), ImageReference::MissingDigest);
    assert_eq!(image_reference(Some((b"image", digest.as_bytes()))), ImageReference::Valid);
}
#[test]
fn generation_and_capacity_refuse_any_zero() {
    assert!(positive_generation(1));
    assert!(!positive_generation(0));
    assert!(positive_capacity(1, 1));
    assert!(!positive_capacity(0, 1));
    assert!(!positive_capacity(1, 0));
}

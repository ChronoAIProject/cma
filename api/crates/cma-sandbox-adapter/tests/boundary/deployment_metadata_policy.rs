use cma_sandbox_adapter::deployment_metadata_policy::*;

#[test]
fn metadata_keeps_original_positive_generation_and_labels() {
    assert!(metadata_text_valid("é", 2));
    assert!(!metadata_text_valid("é", 1));
    assert!(!metadata_text_valid(" leading", 64));
    assert!(!metadata_text_valid("trailing ", 64));
    assert!(!metadata_text_valid("control\0", 64));
    assert_eq!(metadata_generation(b"1"), Some(1));
    assert_eq!(metadata_generation(b"18446744073709551615"), Some(u64::MAX));
    for value in [b"".as_slice(), b"0", b"01", b"+1", b"1 ", b"18446744073709551616"] {
        assert_eq!(metadata_generation(value), None);
    }
}

#[test]
fn deployment_refusals_keep_original_order() {
    use DeploymentSpecAdmission::*;
    assert!(absolute_deployment_path(b"/"));
    assert!(!absolute_deployment_path(b"/a\0"));
    assert!(!absolute_deployment_path(b"relative"));
    assert_eq!(deployment_spec_admission("", 0, 0, b"", b""), InvalidSandbox);
    assert_eq!(deployment_spec_admission("sandbox", 0, 1, b"", b""), InvalidCapacity);
    assert_eq!(deployment_spec_admission("sandbox", 1, 1, b"/home", b"bad"), InvalidPaths);
    assert_eq!(deployment_spec_admission("sandbox", 1, 1, b"/home", b"/program"), Accepted);
    assert!(!fingerprint_metadata_included("cma/control-plane"));
    assert!(!fingerprint_metadata_included("cma/runtime-allocation-key"));
    assert!(fingerprint_metadata_included("cma/image-sha256"));
    assert!(image_identity_matches("alpha", "alpha"));
    assert!(!image_identity_matches("alpha", "beta"));
}

#[test]
fn fingerprint_framing_keeps_optional_timeout_and_length() {
    for length in [0, 1, 17, usize::MAX] {
        assert_eq!(deployment_hash_length(length), u64::try_from(length).unwrap_or(u64::MAX));
    }
    assert_eq!(deployment_hash_timeout(None), (0, None));
    assert_eq!(deployment_hash_timeout(Some(0)), (1, Some(0)));
    assert_eq!(deployment_hash_timeout(Some(u64::MAX)), (1, Some(u64::MAX)));
}

#[test]
fn provider_metadata_preserves_first_refusal_and_actual_fields() {
    use cma_sandbox_adapter::deployment_metadata_policy::{provider_metadata_admission, MetadataField::*, ProviderMetadataRefusal::*};
    use std::cell::RefCell;
    let reads = RefCell::new(Vec::new());
    let result = provider_metadata_admission(|field| {
        reads.borrow_mut().push(field);
        match field {
            Sandbox => Some("valid"),
            Specification => None,
            _ => panic!("later label read after missing specification"),
        }
    });
    assert_eq!(result, Err(Missing(Specification)));
    assert_eq!(*reads.borrow(), vec![Sandbox, Specification]);
    let spec = "a".repeat(43);
    let image = "b".repeat(43);
    let result = provider_metadata_admission(|field| match field {
        Sandbox => Some("sandbox"),
        Specification => Some(&spec),
        Image => Some(&image),
        Contract => Some("4"),
        Generation => Some("19"),
    }).unwrap();
    assert_eq!((result.sandbox, result.specification, result.image, result.contract, result.generation),
        ("sandbox", spec.as_str(), image.as_str(), "4", 19));
    assert_eq!(provider_metadata_admission(|_| Some(" ")), Err(Missing(Sandbox)));
}

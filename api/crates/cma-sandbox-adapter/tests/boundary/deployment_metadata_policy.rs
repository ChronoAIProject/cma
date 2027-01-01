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

#[test]
fn provider_fingerprint_frame_preserves_every_ordered_field() {
    use cma_runtime_wire::byte_sink::ByteSink;
    use cma_sandbox_adapter::provider_fingerprint_framing::*;

    #[derive(Default)]
    struct RecordingSink(Vec<u8>);
    impl ByteSink for RecordingSink {
        fn append(&mut self, bytes: &[u8]) {
            self.0.extend_from_slice(bytes);
        }
    }

    fn field(bytes: &mut Vec<u8>, value: &str) {
        bytes.extend((value.len() as u64).to_be_bytes());
        bytes.extend(value.as_bytes());
    }

    let mut actual = RecordingSink::default();
    let entries = ["entry".to_owned(), "é".to_owned()];
    let env = [("one", "first"), ("two", "second")];
    let resources = [("cpu", "100m")];
    let metadata = [("a", "kept"), ("cma/control-plane", "removed"), ("cma/runtime-allocation-key", "removed")];

    assert_eq!(encode_provider_fingerprint_base(&mut actual, "image", &entries, &env, &resources, Some(37), &[("cma/spec-sha256", "recursive")]), Err(()));
    assert!(actual.0.is_empty());

    encode_provider_fingerprint_base(&mut actual, "image", &entries, &env, &resources, Some(37), &metadata).unwrap();
    encode_provider_fingerprint_volumes(&mut actual, None);
    let mut expected = b"cma-provider-sandbox-request-v1\0".to_vec();
    field(&mut expected, "image");
    expected.extend(2u64.to_be_bytes());
    field(&mut expected, "entry");
    field(&mut expected, "é");
    for pairs in [env.as_slice(), resources.as_slice()] {
        expected.extend((pairs.len() as u64).to_be_bytes());
        for (key, value) in pairs {
            field(&mut expected, key);
            field(&mut expected, value);
        }
    }
    expected.push(1);
    expected.extend(37u64.to_be_bytes());
    expected.extend(1u64.to_be_bytes());
    field(&mut expected, "a");
    field(&mut expected, "kept");
    assert_eq!(actual.0, expected);
    encode_provider_fingerprint_volumes(&mut actual, Some("[1,2]"));
    expected.extend(b"\0cma-provider-volumes-v1\0");
    field(&mut expected, "[1,2]");
    assert_eq!(actual.0, expected);
}

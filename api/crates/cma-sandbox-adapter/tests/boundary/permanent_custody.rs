#[test]
fn custody_body_limits_preserve_the_declared_and_streamed_edges() {
    use cma_sandbox_adapter::permanent_custody::body_policy::{
        custody_body_chunk_allowed, custody_body_declaration_allowed,
    };

    assert!(custody_body_declaration_allowed(None, 0));
    assert!(custody_body_declaration_allowed(Some(16), 16));
    assert!(!custody_body_declaration_allowed(Some(17), 16));
    assert!(custody_body_chunk_allowed(15, 1, 16));
    assert!(custody_body_chunk_allowed(16, 0, 16));
    assert!(!custody_body_chunk_allowed(16, 1, 16));
    assert!(custody_body_chunk_allowed(usize::MAX, 1, usize::MAX));
    assert!(!custody_body_chunk_allowed(usize::MAX, 1, usize::MAX - 1));
}

#[test]
fn custody_permissions_require_the_exact_role_pair() {
    use cma_sandbox_adapter::permanent_custody::permission_policy::custody_permissions_allowed;

    let bucket = Some("storage.buckets.get");
    let create = Some("storage.objects.create");
    let get = Some("storage.objects.get");
    assert!(custody_permissions_allowed(2, bucket, create, true));
    assert!(custody_permissions_allowed(2, get, bucket, false));
    assert!(!custody_permissions_allowed(2, bucket, get, true));
    assert!(!custody_permissions_allowed(2, bucket, create, false));
    assert!(!custody_permissions_allowed(2, create, create, true));
    assert!(!custody_permissions_allowed(2, bucket, None, false));
    assert!(!custody_permissions_allowed(3, bucket, create, true));
}

#[test]
fn custody_constructor_requires_exact_bucket_name_boundaries() {
    use cma_sandbox_adapter::permanent_custody::GcsCustody;

    for (bucket, allowed) in [
        ("a0".to_owned(), false),
        ("a-0".to_owned(), true),
        ("0".repeat(63), true),
        ("0".repeat(64), false),
        ("-a0".to_owned(), false),
        ("0a-".to_owned(), false),
        ("A-0".to_owned(), false),
        ("a_0".to_owned(), false),
        ("a.0".to_owned(), false),
        ("aé0".to_owned(), false),
    ] {
        let result = GcsCustody::new(
            bucket.clone(),
            "de98646f-1234-4234-8234-0123456789ab".into(),
            None,
            "/custody/verifier".into(),
        );
        if allowed {
            assert!(result.is_ok(), "{bucket}");
        } else {
            assert_eq!(
                result.err(),
                Some("permanent archive custody could not be verified"),
                "{bucket}"
            );
        }
    }
}

#[test]
fn custody_http_success_uses_the_complete_2xx_range() {
    use cma_sandbox_adapter::permanent_custody::upload_policy::custody_http_success;

    assert!(!custody_http_success(199));
    assert!(custody_http_success(200));
    assert!(custody_http_success(299));
    assert!(!custody_http_success(300));
}

#[test]
fn custody_bearer_text_preserves_ascii_boundaries() {
    use cma_sandbox_adapter::permanent_custody::request_policy::custody_bearer_text_allowed;

    assert!(!custody_bearer_text_allowed(b""));
    assert!(!custody_bearer_text_allowed(b"a b"));
    assert!(!custody_bearer_text_allowed(b"a\tb"));
    assert!(!custody_bearer_text_allowed(&[b'a', 127]));
    assert!(custody_bearer_text_allowed(b"!~"));
    assert!(custody_bearer_text_allowed("é".as_bytes()));
}

#[test]
fn custody_reads_always_use_the_independent_verifier() {
    use cma_sandbox_adapter::permanent_custody::request_policy::custody_credential_path;
    use std::path::PathBuf;

    let create = PathBuf::from("/fixture/create");
    let verify = PathBuf::from("/fixture/verify");
    assert_eq!(
        custody_credential_path(true, Some(&create), &verify),
        Some(&create)
    );
    assert_eq!(custody_credential_path(true, None, &verify), None);
    assert_eq!(
        custody_credential_path(false, Some(&create), &verify),
        Some(&verify)
    );
    assert_eq!(custody_credential_path(false, None, &verify), Some(&verify));
}

#[test]
fn custody_key_preserves_namespace_and_operation() {
    use cma_sandbox_adapter::permanent_custody::key_policy::custody_key_admitted;

    let operation = "65f1fba0-61c3-4684-a09b-2322f3a1b6bb";
    assert!(custody_key_admitted(operation, operation, true));
    assert!(!custody_key_admitted(operation, operation, false));
    assert!(!custody_key_admitted("wrong", operation, true));
    let nil = "00000000-0000-0000-0000-000000000000";
    assert!(!custody_key_admitted(nil, nil, true));

    use cma_sandbox_adapter::permanent_custody::{
        key_policy::{custody_key_owner, custody_key_parts, custody_operation_is_canonical},
        GcsCustody,
    };

    const OPERATION: &str = "de98646f-1234-4234-8234-0123456789ab";
    const NIL: &str = "00000000-0000-0000-0000-000000000000";
    assert!(custody_operation_is_canonical(OPERATION, OPERATION));
    assert!(!custody_operation_is_canonical(
        &OPERATION.to_uppercase(),
        OPERATION
    ));
    assert!(!custody_operation_is_canonical(NIL, NIL));
    assert_eq!(
        custody_key_parts(&["retirement-v1", OPERATION, "digest"]),
        Some((OPERATION, "digest"))
    );
    assert_eq!(
        custody_key_parts(&["retirement-v1", OPERATION, "digest", ""]),
        None
    );
    assert_eq!(
        custody_key_parts(&["retirement-v2", OPERATION, "digest"]),
        None
    );
    assert!(custody_key_owner(OPERATION, OPERATION));
    assert!(!custody_key_owner("foreign", OPERATION));
    for operation in [OPERATION.to_uppercase(), NIL.into(), "malformed".into()] {
        assert!(
            GcsCustody::new("fixture".into(), operation, None, "/fixture/verify".into()).is_err()
        );
    }
}

#[test]
fn custody_read_requires_exact_digest_positive_generation_and_bounded_size() {
    use cma_sandbox_adapter::permanent_custody::key_policy::custody_read_fields_allowed;

    const CAP: u64 = 67_108_864;
    assert!(custody_read_fields_allowed(
        "digest",
        "digest",
        Some(1),
        CAP
    ));
    assert!(!custody_read_fields_allowed(
        "digest",
        "digest",
        Some(1),
        CAP + 1
    ));
    assert!(!custody_read_fields_allowed(
        "digest",
        "digest",
        Some(0),
        CAP
    ));
    assert!(!custody_read_fields_allowed("digest", "digest", None, CAP));
    assert!(!custody_read_fields_allowed(
        "foreign",
        "digest",
        Some(1),
        CAP
    ));
}

#[test]
fn custody_credential_path_components() {
    use cma_sandbox_adapter::permanent_custody::configuration_policy::*;

    assert!(custody_path_is_absolute(&[b"/", b"verify"]));
    assert!(!custody_path_is_absolute(&[b".", b"verify"]));
    assert!(!custody_path_is_absolute(&[]));
    assert!(custody_paths_match(&[b"/", b"verify"], &[b"/", b"verify"]));
    assert!(!custody_paths_match(&[b"/", b"verify"], &[b"/", b"other"]));
    assert!(!custody_paths_match(&[b"/", b"verify"], &[b"/"]));
}

#[test]
fn custody_constructor_compares_native_credential_paths() {
    use cma_sandbox_adapter::permanent_custody::GcsCustody;
    use std::{ffi::OsString, os::unix::ffi::OsStringExt, path::PathBuf};

    let build = |writer, verifier| {
        GcsCustody::new(
            "fixture".into(),
            "de98646f-1234-4234-8234-0123456789ab".into(),
            writer,
            verifier,
        )
    };
    assert!(build(None, "/fixture/verify".into()).is_ok());
    assert!(build(Some("/fixture//./verify/".into()), "/fixture/verify".into()).is_err());
    assert!(build(Some("fixture/create".into()), "/fixture/verify".into()).is_err());
    assert!(build(None, "fixture/verify".into()).is_err());
    assert!(build(Some("/fixture/../verify".into()), "/verify".into()).is_ok());

    let raw = |name| PathBuf::from(OsString::from_vec(vec![b'/', name]));
    assert!(build(Some(raw(0xff)), raw(0xff)).is_err());
    assert!(build(Some(raw(0xff)), raw(0xfe)).is_ok());
}

#[test]
fn custody_readback_compares_every_receipt_and_policy_field() {
    use cma_sandbox_adapter::permanent_custody::readback_policy::custody_readback_bytes_match;

    assert!(custody_readback_bytes_match(
        5,
        5,
        Some("expected"),
        "expected"
    ));
    assert!(!custody_readback_bytes_match(
        4,
        5,
        Some("expected"),
        "expected"
    ));
    assert!(!custody_readback_bytes_match(
        5,
        5,
        Some("changed"),
        "expected"
    ));
    assert!(!custody_readback_bytes_match(5, 5, None, "expected"));

    use cma_sandbox_adapter::permanent_custody::{
        readback_policy::*, CustodyPolicy, ObjectReceipt,
    };

    let policy = CustodyPolicy {
        format: 1,
        bucket: "fixture".into(),
        metageneration: "001".into(),
        permanent_hold: true,
        private_uniform_access: true,
        independent_read_only: true,
    };
    assert!(custody_policy_matches((&policy).into(), (&policy).into()));
    for changed in [
        CustodyPolicy {
            format: 2,
            ..policy.clone()
        },
        CustodyPolicy {
            bucket: "other".into(),
            ..policy.clone()
        },
        CustodyPolicy {
            metageneration: "1".into(),
            ..policy.clone()
        },
        CustodyPolicy {
            permanent_hold: false,
            ..policy.clone()
        },
        CustodyPolicy {
            private_uniform_access: false,
            ..policy.clone()
        },
        CustodyPolicy {
            independent_read_only: false,
            ..policy.clone()
        },
    ] {
        assert!(!custody_policy_matches((&policy).into(), (&changed).into()));
    }
    let receipt = ObjectReceipt {
        key: "fixture".into(),
        generation: "001".into(),
        sha256: "literal".into(),
        bytes: 11,
    };
    assert!(custody_receipt_matches(
        (&receipt).into(),
        (&receipt).into()
    ));
    for changed in [
        ObjectReceipt {
            key: "other".into(),
            ..receipt.clone()
        },
        ObjectReceipt {
            generation: "1".into(),
            ..receipt.clone()
        },
        ObjectReceipt {
            sha256: "other".into(),
            ..receipt.clone()
        },
        ObjectReceipt {
            bytes: 12,
            ..receipt.clone()
        },
    ] {
        assert!(!custody_receipt_matches(
            (&receipt).into(),
            (&changed).into()
        ));
    }
}

#[test]
fn custody_policy_serialization_and_digest() {
    use cma_sandbox_adapter::permanent_custody::{
        readback_policy::custody_policy_digest_input, CustodyPolicy,
    };

    let policy = CustodyPolicy {
        format: 1,
        bucket: "fixture".into(),
        metageneration: "001".into(),
        permanent_hold: true,
        private_uniform_access: true,
        independent_read_only: true,
    };
    assert_eq!(
        policy.sha256().unwrap(),
        "49853e118679f8eb184b1e1c2631214a0042dbd6afd3cd2140b6a9baa193169e",
    );
    assert_eq!(
        custody_policy_digest_input(Ok::<_, ()>(b"unchanged")),
        Ok(b"unchanged")
    );
    assert_eq!(
        custody_policy_digest_input(Err::<&[u8], _>(())),
        Err("permanent archive custody could not be verified"),
    );
}

#[test]
fn custody_request_shape_keeps_original_provider_fields() {
    use cma_sandbox_adapter::permanent_custody::request_policy::*;

    assert_eq!(custody_upload_path(true), Some("upload"));
    assert_eq!(custody_upload_path(false), None);
    assert_eq!(
        custody_request_payload(Some(vec![])),
        Some(("application/octet-stream", Vec::<u8>::new()))
    );
    assert_eq!(
        custody_request_payload(Some(b"fixture")),
        Some(("application/octet-stream", b"fixture"))
    );
    assert_eq!(custody_request_payload(None::<&[u8]>), None);
    assert_eq!(
        custody_generation_query(Some("001")),
        Some(("generation", "001"))
    );
    assert_eq!(custody_generation_query(Some("")), Some(("generation", "")));
    assert_eq!(custody_generation_query(None), None);
}

#[test]
fn custody_upload_reply_selects_exact_reconciliation() {
    use cma_sandbox_adapter::permanent_custody::upload_policy::{
        custody_upload_disposition, CustodyUploadDisposition,
    };

    assert!(matches!(
        custody_upload_disposition::<u16>(None),
        CustodyUploadDisposition::Reconcile
    ));
    for status in [200, 299, 412] {
        assert!(matches!(
            custody_upload_disposition(Some((status, status))),
            CustodyUploadDisposition::BoundThenReconcile(actual) if status == actual
        ));
    }
    for status in [199, 300, 409, 411, 413, 500] {
        assert!(matches!(
            custody_upload_disposition(Some((status, status))),
            CustodyUploadDisposition::Refuse
        ));
    }
}

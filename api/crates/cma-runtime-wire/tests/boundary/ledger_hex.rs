use cma_runtime_wire::runtime_ledger_collection::{
    CollectionGroup, CollectionObservation, CollectionRequest, LedgerCandidatePageV1,
    LedgerGroupAuthorityV1, LedgerGroupDecisionV1, LedgerGroupEvidenceV1, LedgerResourceRevisionV1,
};
use cma_runtime_wire::runtime_ledger_collection_artifact::LedgerCollectionArtifactReferenceV1;
use cma_runtime_wire::runtime_ledger_maintenance::{
    valid_sha256, LedgerBindingArtifactV1, LedgerBindingRefusal, LedgerBindingV1,
    LedgerSourceFormatV1,
};
use cma_runtime_wire::stale_turn::valid_image_digests;

#[test]
fn runtime_image_qualification_uses_exact_fields_and_the_last_at_sign() {
    use cma_runtime_wire::stale_turn::image_is_qualified;

    for (fields, observed, expected) in [
        ("xyz,abc,def", "repo@tag@abc", true),
        ("xyz,abc,def", "abc", true),
        ("xyz,abc,def", "repo@ab", false),
        ("xyz,abc,def", "repo@ABC", false),
        ("xyz, abc,def", "abc", false),
        ("é,東京", "repo@東京", true),
        ("abc,", "repo@", true),
        ("abc", "repo@", false),
        ("", "", true),
    ] {
        assert_eq!(image_is_qualified(fields, observed), expected);
    }
}
use sha2::{Digest, Sha256};

const HEX: &str = "0123456789abcdef";

fn hex_text(width: usize) -> String {
    HEX.repeat(width.div_ceil(HEX.len()))[..width].to_owned()
}

fn every_hex_case(width: usize, mut check: impl FnMut(&str, bool)) {
    for len in 0..=width + 1 {
        check(&hex_text(len), len == width);
    }
    check(&hex_text(width + 64), false);
    for position in 0..width {
        for byte in 0..=127u8 {
            let mut candidate = hex_text(width).into_bytes();
            candidate[position] = byte;
            let value = String::from_utf8(candidate).unwrap();
            check(&value, HEX.as_bytes().contains(&byte));
        }
    }
    // Preserve the byte length while inserting two-, three- or four-byte scalars
    // at every possible start. Include a single scalar on its own.
    for scalar in [
        'é',
        'à',
        '\u{85}',
        '\u{301}',
        '\u{200b}',
        '０',
        'ｆ',
        '😀',
        '\u{10ffff}',
    ] {
        check(&scalar.to_string(), false);
        check(&scalar.to_string().repeat(width), false);
        for position in 0..=width - scalar.len_utf8() {
            let mut candidate = hex_text(width);
            candidate.replace_range(position..position + scalar.len_utf8(), &scalar.to_string());
            check(&candidate, false);
        }
    }
}

fn representative_hex_cases(width: usize, mut check: impl FnMut(&str, bool)) {
    check(&hex_text(width), true);
    check(&"0".repeat(width), true);
    check(&"f".repeat(width), true);
    for len in [0, 31, 32, 33, 63, 64, 65, 128] {
        check(&hex_text(len), len == width);
    }
    for position in [0, width / 2, width - 1] {
        for byte in [
            b'/', b'0', b'9', b':', b'A', b'F', b'`', b'a', b'f', b'g', b' ', b'\0', 127,
        ] {
            let mut candidate = hex_text(width).into_bytes();
            candidate[position] = byte;
            check(
                &String::from_utf8(candidate).unwrap(),
                HEX.as_bytes().contains(&byte),
            );
        }
    }
    let multibyte = format!("{}é", hex_text(width - 2));
    check(&multibyte, false);
}

fn binding() -> LedgerBindingV1 {
    LedgerBindingV1 {
        format: "runtime-ledger-binding-v1".into(),
        sandbox_id: "fixture-sandbox".into(),
        home_identity: "a".repeat(43),
        generation: 7,
        boot_id: hex_text(32),
        roots_sha256: hex_text(64),
        source_format: LedgerSourceFormatV1::V1,
        archive_id: "00000000-0000-0000-0000-000000000001".into(),
        maintenance_id: "fixture-maintenance".into(),
        maintenance_epoch: 2,
        sandbox_revision: 3,
        candidate_sha256: "1".repeat(64),
        recovery_sha256: "2".repeat(64),
        exclusion_receipt_sha256: "3".repeat(64),
    }
}

fn check_binding_field(candidate: &LedgerBindingV1, expected: bool) {
    let refusal = Err(LedgerBindingRefusal::InvalidEvidence);
    let validation = if expected { Ok(()) } else { refusal };
    assert_eq!(candidate.validate(), validation);
    assert_eq!(candidate.validate_for(candidate), validation);
    let wire = serde_json::to_vec(candidate).unwrap();
    let decoded = serde_json::from_slice::<LedgerBindingV1>(&wire);
    let parsed = LedgerBindingArtifactV1::parse(&wire);
    let parsed_for = LedgerBindingArtifactV1::parse_for(&wire, candidate);
    if expected {
        assert!(candidate.binding_sha256().is_ok());
        assert_eq!(decoded.unwrap(), *candidate);
        let artifact = parsed.unwrap();
        assert_eq!(artifact.binding(), candidate);
        assert_eq!(artifact.original_bytes(), wire);
        assert_eq!(parsed_for.unwrap().binding(), candidate);
    } else {
        assert_eq!(
            candidate.binding_sha256(),
            Err(LedgerBindingRefusal::InvalidEvidence)
        );
        let error = decoded.unwrap_err().to_string();
        assert_eq!(
            error.split(" at line ").next(),
            Some("invalid ledger binding field")
        );
        assert_eq!(parsed.unwrap_err(), LedgerBindingRefusal::InvalidEvidence);
        assert_eq!(
            parsed_for.unwrap_err(),
            LedgerBindingRefusal::InvalidEvidence
        );
        let original = binding();
        let valid_bytes = serde_json::to_vec(&original).unwrap();
        assert_eq!(
            LedgerBindingArtifactV1::parse_for(&valid_bytes, candidate).unwrap_err(),
            LedgerBindingRefusal::InvalidEvidence
        );
        assert_eq!(original.validate_for(candidate), refusal);
        assert_eq!(candidate.validate_for(&original), refusal);
    }
}

#[test]
fn ledger_hex_boot_id_keeps_exact_byte_grammar() {
    let original = binding();
    assert_eq!(original.validate(), Ok(()));
    let mut changed = original.clone();

    every_hex_case(32, |value, expected| {
        changed.boot_id = value.to_owned();
        assert_eq!(changed.validate().is_ok(), expected, "boot_id {value:?}");
        let wire = serde_json::to_vec(&changed).unwrap();
        assert_eq!(
            serde_json::from_slice::<LedgerBindingV1>(&wire).is_ok(),
            expected,
            "decoded boot_id {value:?}"
        );
    });
    representative_hex_cases(32, |value, expected| {
        changed.boot_id = value.to_owned();
        check_binding_field(&changed, expected);
    });
}

#[test]
fn ledger_hex_sha256_keeps_exact_byte_grammar() {
    every_hex_case(64, |value, expected| {
        assert_eq!(valid_sha256(value), expected, "SHA-256 text {value:?}");
    });
    for invalid in [
        "a".repeat(32),
        "a".repeat(128),
        format!("sha256:{}", hex_text(64)),
        format!(" {}", hex_text(64)),
        format!("{}\n", hex_text(64)),
    ] {
        assert!(!valid_sha256(&invalid));
    }
}

#[test]
fn provider_scope_requires_exact_lowercase_hex() {
    use cma_runtime_wire::{home_volume::HomeVolumeScope, runtime_failure::WireValueError};

    every_hex_case(64, |value, expected| {
        let scope: HomeVolumeScope =
            serde_json::from_value(serde_json::Value::String(value.to_owned())).unwrap();
        assert_eq!(serde_json::to_value(&scope).unwrap(), value);
        match scope.validate() {
            Ok(()) => assert!(expected, "provider scope {value:?}"),
            Err(WireValueError::Rejected(message)) => {
                assert!(!expected, "provider scope {value:?}");
                assert_eq!(message, "home provider scope is invalid");
            }
            Err(error) => panic!("unexpected provider scope error: {error}"),
        }
    });
}

#[test]
fn ledger_hex_binding_digest_fields_use_the_same_grammar() {
    for field in [
        "roots_sha256",
        "candidate_sha256",
        "recovery_sha256",
        "exclusion_receipt_sha256",
    ] {
        representative_hex_cases(64, |value, expected| {
            let mut changed = binding();
            match field {
                "roots_sha256" => changed.roots_sha256 = value.into(),
                "candidate_sha256" => changed.candidate_sha256 = value.into(),
                "recovery_sha256" => changed.recovery_sha256 = value.into(),
                "exclusion_receipt_sha256" => changed.exclusion_receipt_sha256 = value.into(),
                _ => unreachable!(),
            }
            check_binding_field(&changed, expected);
        });
    }

    let original = binding();
    let mut changed = original.clone();
    changed.roots_sha256 = "f".repeat(64);
    assert_eq!(
        changed.validate_for(&original),
        Err(LedgerBindingRefusal::BindingChanged)
    );
    let bytes = serde_json::to_vec(&changed).unwrap();
    assert_eq!(
        LedgerBindingArtifactV1::parse_for(&bytes, &original).unwrap_err(),
        LedgerBindingRefusal::BindingChanged
    );

    changed.roots_sha256.replace_range(63..64, "G");
    let mut oversized = serde_json::to_vec(&changed).unwrap();
    oversized.resize(8193, b' ');
    assert_eq!(
        LedgerBindingArtifactV1::parse_for(&oversized, &changed).unwrap_err(),
        LedgerBindingRefusal::Oversized
    );
}

fn request() -> CollectionRequest {
    CollectionRequest {
        format: "runtime-ledger-authority-request-v1".into(),
        operation_id: "00000000-0000-0000-0000-000000000002".into(),
        binding: binding(),
        active_revision: 4,
        page_sha256: hex_text(64),
        groups: vec![CollectionGroup::Agent {
            agent_id: "fixture-agent".into(),
        }],
    }
}

#[test]
fn ledger_hex_collection_request_and_binding_are_checked() {
    let mut request = request();
    representative_hex_cases(64, |value, expected| {
        request.page_sha256 = value.into();
        assert_eq!(request.validate(), expected);
        let bytes = serde_json::to_vec(&request).unwrap();
        assert_eq!(CollectionRequest::decode(&bytes).is_some(), expected);
        assert_eq!(request.fingerprint().is_some(), expected);
    });

    let mut page = LedgerCandidatePageV1 {
        format: "runtime-ledger-candidates-v1".into(),
        binding: binding(),
        active_revision: 4,
        cursor: None,
        next_cursor: None,
        groups: request.groups.clone(),
        complete: true,
    };
    let bytes = serde_json::to_vec(&page).unwrap();
    request.page_sha256 = format!("{:x}", Sha256::digest(&bytes));
    assert!(request.matches_page(&bytes, &binding()));
    assert!(LedgerCandidatePageV1::decode_for(&bytes, &binding()).is_some());

    page.binding.boot_id.replace_range(31..32, "G");
    let malformed = serde_json::to_vec(&page).unwrap();
    assert!(!page.validate());
    assert!(LedgerCandidatePageV1::decode_for(&malformed, &binding()).is_none());
    request.page_sha256.replace_range(63..64, "G");
    assert!(!request.matches_page(&bytes, &binding()));
}

fn observation(
    request: &CollectionRequest,
    source: &str,
    resources: &[&str],
) -> CollectionObservation {
    let request_hash = request.fingerprint().unwrap();
    let evidence = LedgerGroupEvidenceV1 {
        format: "runtime-ledger-group-evidence-v1".into(),
        request_sha256: request_hash.clone(),
        binding_sha256: request.binding.binding_sha256().unwrap(),
        group_key: request.groups[0].key(),
        sandbox_revision: request.binding.sandbox_revision,
        resource_revisions: resources
            .iter()
            .map(|resource| LedgerResourceRevisionV1 {
                resource_sha256: (*resource).into(),
                revision: 5,
            })
            .collect(),
        source_sha256: source.into(),
        observed_at: "2020-01-01T00:00:00Z".into(),
        decision: LedgerGroupDecisionV1::SettledDeleted,
    };
    let bytes = serde_json::to_vec(&evidence).unwrap();
    // Keep the independent byte reference and duplicated revisions coherent so
    // malformed hex reaches the actual source/revision checks.
    let observation_hash = format!("{:x}", Sha256::digest(&bytes));
    CollectionObservation {
        format: "runtime-ledger-authority-batch-v1".into(),
        request_sha256: request_hash,
        groups: vec![LedgerGroupAuthorityV1 {
            format: "runtime-ledger-group-authority-v1".into(),
            binding: request.binding.clone(),
            group_key: evidence.group_key,
            sandbox_revision: evidence.sandbox_revision,
            resource_revisions: evidence.resource_revisions,
            observed_at: evidence.observed_at,
            observation_sha256: observation_hash.clone(),
            decision: evidence.decision,
            evidence_reference: format!("sha256:{observation_hash}"),
        }],
        evidence: vec![bytes],
        dependencies_read: 2,
        source_bytes: 512,
    }
}

#[test]
fn ledger_hex_collection_evidence_source_and_resource_are_checked() {
    let request = request();
    let valid = hex_text(64);
    representative_hex_cases(64, |value, expected| {
        for (source, resource) in [(value, valid.as_str()), (valid.as_str(), value)] {
            let observed = observation(&request, source, &[resource]);
            assert_eq!(observed.validate_for(&request), expected);
            assert_eq!(
                CollectionObservation::decode_for(
                    &serde_json::to_vec(&observed).unwrap(),
                    &request
                )
                .is_some(),
                expected
            );
        }
    });

    let first = "0".repeat(64);
    for (last, expected) in [
        ("1".repeat(64), true),
        (format!("{}g", "1".repeat(63)), false),
    ] {
        let observed = observation(&request, &valid, &[&first, &last]);
        assert_eq!(observed.validate_for(&request), expected);
        assert_eq!(
            CollectionObservation::decode_for(&serde_json::to_vec(&observed).unwrap(), &request)
                .is_some(),
            expected
        );
    }
}

#[test]
fn ledger_hex_collection_artifact_hash_fields_are_checked() {
    let valid = hex_text(64);
    let original = LedgerCollectionArtifactReferenceV1 {
        format: "runtime-ledger-collection-reference-v1".into(),
        archive_id: "00000000-0000-0000-0000-000000000001".into(),
        archive_version: 3,
        operation_id: "00000000-0000-0000-0000-000000000002".into(),
        group_key: valid.clone(),
        binding_sha256: valid.clone(),
        plan_sha256: valid.clone(),
        artifacts_sha256: valid,
        artifact_lengths: [1, 2, 3],
    };
    for field in [
        "group_key",
        "binding_sha256",
        "plan_sha256",
        "artifacts_sha256",
    ] {
        representative_hex_cases(64, |value, expected| {
            let mut changed = original.clone();
            match field {
                "group_key" => changed.group_key = value.into(),
                "binding_sha256" => changed.binding_sha256 = value.into(),
                "plan_sha256" => changed.plan_sha256 = value.into(),
                "artifacts_sha256" => changed.artifacts_sha256 = value.into(),
                _ => unreachable!(),
            }
            assert_eq!(changed.validate(), expected, "{field} {value:?}");
        });
    }
}

#[test]
fn ledger_hex_runtime_image_lists_check_each_digest() {
    let valid = format!("sha256:{}", hex_text(64));
    representative_hex_cases(64, |value, expected| {
        let candidate = format!("sha256:{value}");
        assert_eq!(valid_image_digests(&candidate), expected);
        assert_eq!(
            valid_image_digests(&format!("{valid},{candidate}")),
            expected
        );
        assert_eq!(
            valid_image_digests(&format!("{candidate},{valid}")),
            expected
        );
        assert_eq!(
            valid_image_digests(&format!("{valid},{candidate},{valid}")),
            expected
        );
    });
    assert!(!valid_image_digests(""));
    assert!(!valid_image_digests(&hex_text(64)));
    assert!(!valid_image_digests(&format!("SHA256:{}", hex_text(64))));
    assert!(!valid_image_digests(&format!("{valid},")));
    assert!(!valid_image_digests(&format!(" {valid}")));
}

#[test]
fn ledger_collection_artifact_retains_exact_length_bounds() {
    let bytes = br#"{"format":"runtime-ledger-collection-reference-v1","archive_id":"00000000-0000-0000-0000-000000000001","archive_version":3,"operation_id":"00000000-0000-0000-0000-000000000002","group_key":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","binding_sha256":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","plan_sha256":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc","artifacts_sha256":"dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd","artifact_lengths":[2097152,65536,4194304]}"#;
    let original: LedgerCollectionArtifactReferenceV1 = serde_json::from_slice(bytes).unwrap();
    assert!(original.validate());
    assert_eq!(serde_json::to_vec(&original).unwrap(), bytes);
    assert_eq!(
        format!("{original:?}"),
        r#"LedgerCollectionArtifactReferenceV1 { binding_sha256: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", group_key: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", plan_sha256: "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc", artifacts_sha256: "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd", artifact_lengths: [2097152, 65536, 4194304], .. }"#
    );
    for index in 0..3 {
        for length in [0, original.artifact_lengths[index] + 1] {
            let mut changed = original.clone();
            changed.artifact_lengths[index] = length;
            assert!(!changed.validate(), "accepted length {length} at {index}");
        }
    }
    let first = LedgerCollectionArtifactReferenceV1 {
        artifact_lengths: [1; 3],
        ..original
    };
    assert!(first.validate());
}

#[test]
fn ledger_collection_group_identifiers_keep_wire_grammar() {
    let agent = br#"{"kind":"agent","agent_id":" agent "}"#;
    let worktree = br#"{"kind":"worktree","workspace":" ws ","name":"tree"}"#;
    for bytes in [agent.as_slice(), worktree.as_slice()] {
        let group: CollectionGroup = serde_json::from_slice(bytes).unwrap();
        assert!(group.validate());
        assert_eq!(serde_json::to_vec(&group).unwrap(), bytes);
    }
    for bytes in [
        br#"{"kind":"agent","agent_id":""}"#.as_slice(),
        br#"{"kind":"agent","agent_id":"bad\u007f"}"#,
        br#"{"kind":"worktree","workspace":"","name":"tree"}"#,
        br#"{"kind":"worktree","workspace":"ws","name":"bad\u009f"}"#,
    ] {
        assert!(!serde_json::from_slice::<CollectionGroup>(bytes)
            .unwrap()
            .validate());
    }
    for bytes in [
        br#"{"kind":"agent","agent_id":"a","extra":true}"#.as_slice(),
        br#"{"kind":"worktree","workspace":"ws"}"#,
    ] {
        assert!(serde_json::from_slice::<CollectionGroup>(bytes).is_err());
    }
    assert!(CollectionGroup::Agent {
        agent_id: "é".repeat(128)
    }
    .validate());
    assert!(!CollectionGroup::Worktree {
        workspace: "ws".into(),
        name: "é".repeat(129),
    }
    .validate());
}

#[test]
fn ledger_collection_operation_requires_canonical_nonzero_uuid() {
    let mut request = request();
    for (identity, expected) in [
        ("00000000-0000-0000-0000-00000000000a", true),
        ("e7625d24-8a63-4dde-a0c0-4ed8b2499baf", true),
        ("00000000-0000-0000-0000-000000000000", false),
        ("00000000-0000-0000-0000-00000000000A", false),
        ("0000000000000000000000000000000a", false),
        ("{00000000-0000-0000-0000-00000000000a}", false),
    ] {
        request.operation_id = identity.to_owned();
        let bytes = serde_json::to_vec(&request).unwrap();
        assert_eq!(CollectionRequest::decode(&bytes).is_some(), expected);
    }
}

#[test]
fn ledger_collection_cursor_keeps_optional_4096_byte_envelope() {
    let mut page = LedgerCandidatePageV1 {
        format: "runtime-ledger-candidates-v1".into(),
        binding: binding(),
        active_revision: 4,
        cursor: None,
        next_cursor: None,
        groups: Vec::new(),
        complete: true,
    };
    for (cursor, expected) in [
        (None, true),
        (Some(" ".to_owned()), true),
        (Some("é".repeat(2048)), true),
        (Some("é".repeat(2049)), false),
        (Some(String::new()), false),
        (Some("token\u{009f}suffix".to_owned()), false),
    ] {
        page.cursor = cursor;
        let bytes = serde_json::to_vec(&page).unwrap();
        assert_eq!(
            LedgerCandidatePageV1::decode_for(&bytes, &binding()).is_some(),
            expected
        );
    }
}
#[test]
fn ledger_receipt_lists_validate_every_present_digest() {
    use cma_runtime_wire::runtime_ledger_maintenance::ledger_receipt_digests_valid;
    let value = "a".repeat(64);
    let good = Some(value.as_str());
    let bad = Some("invalid");
    assert!(ledger_receipt_digests_valid(&[]));
    assert!(ledger_receipt_digests_valid(&[good]));
    assert!(ledger_receipt_digests_valid(&[good, None, good]));
    assert!(!ledger_receipt_digests_valid(&[good, None, bad]));
    assert!(!ledger_receipt_digests_valid(&[bad, None, good]));
}

#[test]
fn native_home_identifier_list_validates_all_labels() {
    use cma_runtime_wire::agent_sandbox::model::dns_label_list;
    assert!(dns_label_list(&[]));
    assert!(dns_label_list(&["claim"]));
    assert!(dns_label_list(&["claim", "sandbox", "storage"]));
    assert!(!dns_label_list(&["claim", "sandbox", "Storage"]));
    assert!(!dns_label_list(&["Claim", "sandbox", "storage"]));
}

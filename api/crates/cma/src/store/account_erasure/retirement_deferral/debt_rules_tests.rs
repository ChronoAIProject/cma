use super::debt_rules::{
    supplemental_identity_matches, supplemental_key_matches, SupplementalDebt,
};

#[test]
fn supplement_identity_matches_all_retained_fields() {
    let exact = SupplementalDebt {
        field_count: 3,
        generation: 4,
        captured_generation: Some(4),
        shard: 17,
        fence: 9,
        resource_kind: Some("sandbox"),
        resource_id: Some("sbx_owner"),
        debt_kind: Some("credential_revoke"),
        null_source: true,
        exact_payload: true,
    };
    assert!(supplemental_identity_matches(&exact, "sbx_owner", 17));
    assert!(!supplemental_identity_matches(&exact, "sbx_other", 17));
    assert!(!supplemental_identity_matches(&exact, "sbx_owner", 18));
    for changed in [
        SupplementalDebt {
            field_count: 4,
            ..exact
        },
        SupplementalDebt {
            generation: 0,
            captured_generation: Some(0),
            ..exact
        },
        SupplementalDebt {
            captured_generation: None,
            ..exact
        },
        SupplementalDebt {
            captured_generation: Some(5),
            ..exact
        },
        SupplementalDebt { fence: 0, ..exact },
        SupplementalDebt {
            resource_kind: Some("workspace"),
            ..exact
        },
        SupplementalDebt {
            resource_id: None,
            ..exact
        },
        SupplementalDebt {
            debt_kind: Some("other"),
            ..exact
        },
        SupplementalDebt {
            null_source: false,
            ..exact
        },
        SupplementalDebt {
            exact_payload: false,
            ..exact
        },
    ] {
        assert!(!supplemental_identity_matches(&changed, "sbx_owner", 17));
    }
}

#[test]
fn supplement_key_needs_both_exact_values() {
    assert!(supplemental_key_matches(Some("key"), Some("key"), "key"));
    for (id, debt) in [
        (None, Some("key")),
        (Some("other"), Some("key")),
        (Some("key"), None),
        (Some("key"), Some("other")),
        (Some("other"), Some("other")),
    ] {
        assert!(!supplemental_key_matches(id, debt, "key"));
    }
}

#[test]
fn outstanding_supplements_start_with_only_distinct_retained_keys() {
    use super::debt_rules::supplement_outstanding;

    let keys = supplement_outstanding(&["a", "b"]).unwrap();
    assert_eq!(keys.len(), 2);
    assert!(keys.contains("a") && keys.contains("b"));
    assert!(supplement_outstanding(&["a", "b", "a"]).is_none());
}

#[test]
fn exact_settled_receipts_clear_their_supplement_only_once() {
    use super::debt_rules::{settle_supplement, supplement_outstanding, supplements_complete};

    let mut keys = supplement_outstanding(&["a", "b"]).unwrap();
    assert!(!settle_supplement(&mut keys, &String::from("a"), false));
    assert!(!settle_supplement(
        &mut keys,
        &String::from("foreign"),
        true
    ));
    assert_eq!(keys.len(), 2);
    assert!(settle_supplement(&mut keys, &String::from("a"), true));
    assert!(!settle_supplement(&mut keys, &String::from("a"), true));
    assert!(!supplements_complete(&keys));
    assert!(settle_supplement(&mut keys, &String::from("b"), true));
    assert!(supplements_complete(&keys));
    assert!(supplements_complete(&supplement_outstanding(&[]).unwrap()));
}

#[test]
fn a_supplement_uses_only_the_previous_envelope_or_an_observed_absence() {
    use super::debt_rules::{supplemental_write, SupplementalWrite};

    assert!(matches!(
        supplemental_write(None),
        SupplementalWrite::Insert
    ));
    let matched = [true; 14];
    assert!(matches!(
        supplemental_write(Some(&matched)),
        SupplementalWrite::Reuse
    ));
    // Check a single mismatch at either end and at the owner and payload positions.
    for index in [0, 6, 11, 13] {
        let mut fields = matched;
        fields[index] = false;
        assert!(matches!(
            supplemental_write(Some(&fields)),
            SupplementalWrite::Refuse
        ));
    }
    assert!(matches!(
        supplemental_write(Some(&matched[..13])),
        SupplementalWrite::Refuse
    ));
}

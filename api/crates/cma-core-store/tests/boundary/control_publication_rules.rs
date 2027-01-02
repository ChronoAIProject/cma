use cma_core_store::operation_rules::control_publication_rules::*;

#[test]
fn control_lease_requires_all_fields_and_original_fence() {
    let fields = LeaseFields {
        id: Some(&1),
        kind: Some(&2),
        fence: Some(&3),
        owner: Some(&4),
        deadline: Some(&5),
        phase: Some(&6),
        admitted: None,
        expiry: 17,
    };
    let exact = LeaseFilter {
        held: [
            ("op_lease.op_id", &1),
            ("op_lease.op_kind", &2),
            ("op_lease.op_fence", &3),
            ("op_lease.owner_member", &4),
            ("op_lease.deadline_at_ms", &5),
            ("op_lease.phase", &6),
        ],
        origin: ("op_lease.admitted_fence", LeaseField::Absent),
        minimum: ("$gte", "$op_lease.lease_until_ms", 17),
    };
    assert_eq!(
        lease_filter(LeaseFields {
            admitted: Some(&7),
            ..fields
        }),
        Some(LeaseFilter {
            origin: ("op_lease.admitted_fence", LeaseField::Equal(&7)),
            ..exact
        })
    );
    assert_eq!(lease_filter(fields), Some(exact));
    for missing in [
        LeaseFields { id: None, ..fields },
        LeaseFields {
            kind: None,
            ..fields
        },
        LeaseFields {
            fence: None,
            ..fields
        },
        LeaseFields {
            owner: None,
            ..fields
        },
        LeaseFields {
            deadline: None,
            ..fields
        },
        LeaseFields {
            phase: None,
            ..fields
        },
    ] {
        assert_eq!(lease_filter(missing), None);
    }
}

#[test]
fn control_history_scans_without_semantic_evidence() {
    assert_eq!(legacy_summary::<u8>(None), LegacySummary::Scan);
    assert_eq!(legacy_summary(Some((&1, None))), LegacySummary::Scan);
    assert_eq!(legacy_summary(Some((&1, Some(false)))), LegacySummary::Scan);
    assert_eq!(
        legacy_summary(Some((&1, Some(true)))),
        LegacySummary::Use(&1)
    );
}

#[test]
fn control_tail_requires_a_matching_head() {
    assert_eq!(
        legacy_tail(false, true, None, Some(&1), true),
        LegacyTail::NoMatch
    );
    assert_eq!(
        legacy_tail(true, false, None, Some(&1), true),
        LegacyTail::NoMatch
    );
    assert_eq!(
        legacy_tail(true, true, None, Some(&1), true),
        LegacyTail::ReadTail
    );
    assert_eq!(
        legacy_tail(true, true, Some(Some(&1)), Some(&1), true),
        LegacyTail::Verified
    );
    assert_eq!(
        legacy_tail(true, true, Some(Some(&1)), Some(&2), false),
        LegacyTail::NoMatch
    );
    assert_eq!(
        legacy_tail(true, true, Some(None), Some(&1), true),
        LegacyTail::NoMatch
    );
    assert_eq!(
        legacy_tail::<u8>(true, true, Some(None), None, false),
        LegacyTail::Verified
    );
}

#[test]
fn control_legacy_write_requires_guarded_row_before_history() {
    use LegacyWriteStep::*;
    assert_eq!(
        legacy_write_step(true, None, false, None, false),
        LoadSummary
    );
    assert_eq!(
        legacy_write_step(true, Some(false), true, Some(1), true),
        Unsettled
    );
    assert_eq!(
        legacy_write_step(true, Some(true), false, None, false),
        PrepareHistory
    );
    assert_eq!(
        legacy_write_step(false, None, false, None, false),
        CarryIntegrity
    );
    assert_eq!(
        legacy_write_step(true, Some(true), true, None, false),
        WriteRow
    );
    assert_eq!(
        legacy_write_step(true, Some(true), true, Some(0), false),
        Conflict
    );
    assert_eq!(
        legacy_write_step(true, Some(true), true, Some(2), true),
        Conflict
    );
    assert_eq!(
        legacy_write_step(true, Some(true), true, Some(1), false),
        InsertHistory
    );
    assert_eq!(
        legacy_write_step(true, Some(true), true, Some(1), true),
        Published
    );
    assert_eq!(
        legacy_write_step(false, None, true, Some(1), false),
        RowOnly
    );
}

#[test]
fn control_history_captures_its_transaction_agent() {
    let observed = String::from("same Agent");
    let earlier = observed.clone();
    assert!(std::ptr::eq(
        control_capture_source(&observed, &earlier),
        &observed,
    ));
}

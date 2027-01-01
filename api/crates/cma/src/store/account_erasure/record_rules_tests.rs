use super::record_rules::{
    erasure_claim_plan, erasure_cohort, valid_claim_operations, ClaimOperation, ErasureClaimPlan,
    ErasureCohort,
};

#[test]
fn a_real_account_cohort_has_distinct_nonempty_subjects_within_the_bound() {
    use ErasureCohort::{CheckQualification, Empty, Invalid};
    assert!(matches!(erasure_cohort(0, 0, false), Empty));
    assert!(matches!(erasure_cohort(64, 64, false), CheckQualification));
    assert!(matches!(erasure_cohort(65, 65, false), Invalid));
    assert!(matches!(erasure_cohort(5, 4, false), Invalid));
    assert!(matches!(erasure_cohort(5, 5, true), Invalid));
}

#[test]
fn claim_operations_are_read_only_after_sandbox_claims_are_qualified() {
    use ErasureClaimPlan::{InvalidOperations, Prepare, ReadOperations, Unqualified};
    assert!(matches!(
        erasure_claim_plan(false, false, Some(false)),
        Prepare
    ));
    assert!(matches!(
        erasure_claim_plan(true, false, Some(true)),
        Unqualified
    ));
    assert!(matches!(
        erasure_claim_plan(true, true, None),
        ReadOperations
    ));
    assert!(matches!(
        erasure_claim_plan(true, true, Some(false)),
        InvalidOperations
    ));
    assert!(matches!(
        erasure_claim_plan(true, true, Some(true)),
        Prepare
    ));
}

#[test]
fn the_claim_map_requires_exact_owners_and_valid_operations() {
    let owners = ["a", "b"];
    let a = |valid_id| ClaimOperation {
        owner: "a",
        valid_id,
    };
    let b = |valid_id| ClaimOperation {
        owner: "b",
        valid_id,
    };
    assert!(valid_claim_operations(&owners, &[a(true), b(true)]));
    assert!(!valid_claim_operations(&owners, &[a(false), b(true)]));
    assert!(!valid_claim_operations(&owners, &[a(true), b(false)]));
    assert!(!valid_claim_operations(&owners, &[b(true), a(true)]));
    assert!(!valid_claim_operations(&owners, &[a(true)]));
    assert!(valid_claim_operations(&[], &[]));
}

#[test]
fn interrupted_pages_keep_the_original_error_wait_and_progress() {
    use super::record_rules::{erasure_batch_completion, BatchFailure, RecordBatchCompletion};
    use RecordBatchCompletion::{Complete, Failed, Interrupted};

    assert!(matches!(
        erasure_batch_completion::<u64>(None, true, true),
        Complete
    ));
    assert!(matches!(
        erasure_batch_completion(
            Some(BatchFailure {
                cause: 7,
                blocks: true
            }),
            false,
            true
        ),
        Failed(7)
    ));
    for (prior_wait, blocks, expected_wait) in [
        (false, false, false),
        (false, true, true),
        (true, false, true),
    ] {
        assert!(matches!(
            erasure_batch_completion(Some(BatchFailure { cause: 7, blocks }), true, prior_wait),
            Interrupted { cause: 7, waiting } if waiting == expected_wait
        ));
    }
}

#[test]
fn destructive_and_outbox_pages_wait_for_their_actual_claim() {
    use super::record_rules::{page_admission, PageAdmission};
    use PageAdmission::{Apply, ReadConfirmation, Wait};
    assert!(matches!(page_admission("sandboxes", false, None), Apply));
    for (collection, ordinary) in [("outbox_debts", false), ("sandboxes", true)] {
        assert!(matches!(
            page_admission(collection, ordinary, None),
            ReadConfirmation
        ));
        assert!(matches!(
            page_admission(collection, ordinary, Some(true)),
            Apply
        ));
        assert!(matches!(
            page_admission(collection, ordinary, Some(false)),
            Wait
        ));
    }
}

#[test]
fn a_destructive_match_precedes_reference_redaction() {
    use super::record_rules::{record_route, RecordRoute};
    use RecordRoute::{BlockExecution, CheckDelete, EraseExecution, Keep, ReadReferences, Redact};
    assert!(matches!(
        record_route(true, false, false, Some(true)),
        CheckDelete
    ));
    assert!(matches!(
        record_route(true, true, false, Some(true)),
        BlockExecution
    ));
    assert!(matches!(
        record_route(true, true, true, None),
        EraseExecution
    ));
    assert!(matches!(
        record_route(false, true, true, None),
        ReadReferences
    ));
    assert!(matches!(
        record_route(false, false, false, Some(true)),
        Redact
    ));
    assert!(matches!(
        record_route(false, true, false, Some(false)),
        Keep
    ));
}

#[test]
fn the_batch_checks_billing_before_reading_profiles_or_a_delete_page() {
    use super::record_rules::{record_prerequisite, RecordPrerequisite};
    use RecordPrerequisite::{ReadBilling, ReadPage, ReadProfiles, Wait};
    assert!(matches!(record_prerequisite(true, false, false), Wait));
    assert!(matches!(
        record_prerequisite(false, false, true),
        ReadBilling
    ));
    assert!(matches!(
        record_prerequisite(false, true, false),
        ReadProfiles
    ));
    assert!(matches!(record_prerequisite(false, true, true), ReadPage));
}

#[test]
fn only_an_uncontested_page_advances_and_the_scan_stops_at_the_real_bound() {
    use super::record_rules::page_progress;
    let open = page_progress(false, false, true, false, 63);
    assert!(open.save_position && open.advance && open.read_next);
    let at_limit = page_progress(false, false, true, false, 64);
    assert!(at_limit.save_position && at_limit.advance && !at_limit.read_next);
    let incomplete = page_progress(false, false, false, true, 63);
    assert!(incomplete.save_position && !incomplete.advance && !incomplete.read_next);
    for (waiting, contested) in [(true, false), (false, true), (true, true)] {
        let stopped = page_progress(waiting, contested, true, false, 0);
        assert!(!stopped.save_position && !stopped.advance && !stopped.read_next);
    }
}

#[test]
fn an_unknown_or_changed_namespace_reopens_indexes_and_the_scan() {
    use super::record_rules::{namespace_progress, NamespaceReceipt};
    let retained = || NamespaceReceipt {
        allocation_absent: Some(false),
        observer_absent: Some(true),
        usage_absent: Some(false),
    };
    let unchanged = namespace_progress(retained(), retained(), true, true);
    assert!(!unchanged.restart && !unchanged.prepare_indexes);
    let needs_indexes = namespace_progress(retained(), retained(), true, false);
    assert!(!needs_indexes.restart && needs_indexes.prepare_indexes);
    let changed_execution = namespace_progress(retained(), retained(), false, true);
    assert!(changed_execution.restart && changed_execution.prepare_indexes);
    for changed in [
        NamespaceReceipt {
            allocation_absent: None,
            ..retained()
        },
        NamespaceReceipt {
            observer_absent: Some(false),
            ..retained()
        },
        NamespaceReceipt {
            usage_absent: Some(true),
            ..retained()
        },
    ] {
        let result = namespace_progress(changed, retained(), true, true);
        assert!(result.restart && result.prepare_indexes);
    }
}

#[test]
fn outbox_wait_zero_and_acknowledged_count_are_distinct() {
    use super::record_rules::{debt_page, DebtPage};
    assert!(matches!(debt_page(None), DebtPage::Wait));
    assert!(matches!(debt_page(Some(0)), DebtPage::Continue));
    assert!(matches!(debt_page(Some(12)), DebtPage::Count(12)));
}

#[test]
fn an_empty_nonfinal_page_saves_the_scan_position() {
    use super::record_rules::{page_read, PageRead};
    assert!(matches!(page_read(true, false), PageRead::Save));
    assert!(matches!(page_read(true, true), PageRead::Advance));
    assert!(matches!(page_read(false, true), PageRead::Inspect));
    assert!(matches!(page_read(false, false), PageRead::Inspect));
}

#[test]
fn each_scan_restart_preserves_only_the_right_checkpoints() {
    use super::record_rules::{restart_record_scan, RecordRestart};
    for (cause, bill, graph) in [
        (RecordRestart::NamespaceChanged, true, false),
        (RecordRestart::InventoryExpanded, false, false),
        (RecordRestart::LateReference, false, true),
    ] {
        let reset = restart_record_scan::<_, u8>(cause, Some(12), true);
        assert_eq!(
            (reset.operation, reset.after, reset.selector),
            (0, None, None)
        );
        assert_eq!(reset.billing_after, bill.then_some(12));
        assert_eq!(
            (reset.billing_checked, reset.rebuild_references),
            (bill, graph)
        );
    }
}

#[test]
fn off_pass_rules_may_delete_but_cannot_confirm_redact_or_attribute() {
    use super::record_rules::{record_selector, SelectorClass};
    let class = SelectorClass {
        indexed: true,
        destructive: true,
        reference: true,
        proven_absent: true,
    };
    let other = record_selector(&class, false);
    assert!(other.test_delete);
    assert!(
        !other.confirm_page
            && !other.test_reference
            && !other.test_absence
            && !other.attribute_hold
    );
    let current = record_selector(&class, true);
    assert!(
        current.test_delete
            && current.confirm_page
            && current.test_reference
            && current.test_absence
            && current.attribute_hold
    );
    let plain = SelectorClass {
        indexed: true,
        destructive: false,
        reference: false,
        proven_absent: false,
    };
    let current = record_selector(&plain, true);
    assert!(current.attribute_hold);
    assert!(
        !current.test_delete
            && !current.confirm_page
            && !current.test_reference
            && !current.test_absence
    );
}

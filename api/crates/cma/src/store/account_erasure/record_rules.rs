//! Decide whether an Account record batch may enter its destructive plan.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("record_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ErasureCohort {
    Empty,
    Invalid,
    CheckQualification,
}

#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures erasure_cohort_rule(targets, distinct, empty_subject, next),
))]
pub fn erasure_cohort(targets: usize, distinct: usize, empty_subject: bool) -> ErasureCohort {
    if targets == 0 {
        ErasureCohort::Empty
    } else if targets != distinct || empty_subject || distinct > 64 {
        ErasureCohort::Invalid
    } else {
        ErasureCohort::CheckQualification
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ErasureClaimPlan {
    Prepare,
    Unqualified,
    ReadOperations,
    InvalidOperations,
}

#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures erasure_claim_plan_rule(enabled, qualified, operations, next),
))]
pub fn erasure_claim_plan(
    enabled: bool,
    qualified: bool,
    operations: Option<bool>,
) -> ErasureClaimPlan {
    if !enabled {
        return ErasureClaimPlan::Prepare;
    }
    if !qualified {
        return ErasureClaimPlan::Unqualified;
    }
    match operations {
        None => ErasureClaimPlan::ReadOperations,
        Some(true) => ErasureClaimPlan::Prepare,
        Some(false) => ErasureClaimPlan::InvalidOperations,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClaimOperation<'a> {
    pub owner: &'a str,
    pub valid_id: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures erasure_claim_operations_rule(cohort@, operations@, valid),
))]
pub fn valid_claim_operations(cohort: &[&str], operations: &[ClaimOperation<'_>]) -> bool {
    if cohort.len() != operations.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= cohort.len(),
            cohort.len() == operations.len(),
            forall |i: int| 0 <= i < index ==>
                (#[trigger] operations@[i]).owner@ == cohort@[i]@ && operations@[i].valid_id,
        decreases cohort.len() - index
    ))]
    while index < cohort.len() {
        if operations[index].owner != cohort[index] || !operations[index].valid_id {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BatchFailure<E> {
    pub cause: E,
    pub blocks: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RecordBatchCompletion<E> {
    Complete,
    Failed(E),
    Interrupted { cause: E, waiting: bool },
}

#[cfg_attr(verus_keep_ghost, verus_spec(completion =>
    ensures erasure_batch_completion_rule(failure, progressed, waiting, completion),
))]
pub fn erasure_batch_completion<E>(
    failure: Option<BatchFailure<E>>,
    progressed: bool,
    waiting: bool,
) -> RecordBatchCompletion<E> {
    match failure {
        None => RecordBatchCompletion::Complete,
        Some(failure) if progressed => RecordBatchCompletion::Interrupted {
            cause: failure.cause,
            waiting: waiting || failure.blocks,
        },
        Some(failure) => RecordBatchCompletion::Failed(failure.cause),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RecordRoute {
    CheckDelete,
    EraseExecution,
    BlockExecution,
    ReadReferences,
    Redact,
    Keep,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route =>
    ensures erasure_record_route_rule(destructive, execution, qualified, referenced, route),
))]
pub fn record_route(
    destructive: bool,
    execution: bool,
    qualified: bool,
    referenced: Option<bool>,
) -> RecordRoute {
    if destructive {
        return if !execution {
            RecordRoute::CheckDelete
        } else if qualified {
            RecordRoute::EraseExecution
        } else {
            RecordRoute::BlockExecution
        };
    }
    match referenced {
        None => RecordRoute::ReadReferences,
        Some(true) => RecordRoute::Redact,
        Some(false) => RecordRoute::Keep,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PageAdmission {
    ReadConfirmation,
    Apply,
    Wait,
}

#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures erasure_page_admission_rule(collection, destructive_or_reference, confirmed, action),
))]
pub fn page_admission(
    collection: &str,
    destructive_or_reference: bool,
    confirmed: Option<bool>,
) -> PageAdmission {
    if !(collection == "outbox_debts" || destructive_or_reference) {
        return PageAdmission::Apply;
    }
    match confirmed {
        None => PageAdmission::ReadConfirmation,
        Some(true) => PageAdmission::Apply,
        Some(false) => PageAdmission::Wait,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RecordPrerequisite {
    Wait,
    ReadBilling,
    ReadProfiles,
    ReadPage,
}

#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures erasure_record_prerequisite_rule(waiting, billing_checked, profiles_ready, next),
))]
pub fn record_prerequisite(
    waiting: bool,
    billing_checked: bool,
    profiles_ready: bool,
) -> RecordPrerequisite {
    if waiting {
        RecordPrerequisite::Wait
    } else if !billing_checked {
        RecordPrerequisite::ReadBilling
    } else if !profiles_ready {
        RecordPrerequisite::ReadProfiles
    } else {
        RecordPrerequisite::ReadPage
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PageProgress {
    pub save_position: bool,
    pub advance: bool,
    pub read_next: bool,
}

/// Read at most 64 more pages under the current gates before saving the cursor
/// and checking the gates again. A page that erases data was therefore gated
/// at most 64 page reads earlier, within the intended lease renewal interval.
#[cfg_attr(verus_keep_ghost, verus_spec(progress =>
    ensures erasure_page_progress_rule(waiting, contested, complete, progressed, untouched, progress),
))]
pub fn page_progress(
    waiting: bool,
    contested: bool,
    complete: bool,
    progressed: bool,
    untouched: usize,
) -> PageProgress {
    let save_position = !waiting && !contested;
    PageProgress {
        save_position,
        advance: save_position && complete,
        read_next: save_position && !progressed && untouched < 64,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NamespaceReceipt {
    pub allocation_absent: Option<bool>,
    pub observer_absent: Option<bool>,
    pub usage_absent: Option<bool>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NamespaceProgress {
    pub restart: bool,
    pub prepare_indexes: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(progress =>
    ensures erasure_namespace_progress_rule(saved, observed, execution_same, indexes_ready, progress),
))]
pub fn namespace_progress(
    saved: NamespaceReceipt,
    observed: NamespaceReceipt,
    execution_same: bool,
    indexes_ready: bool,
) -> NamespaceProgress {
    let restart = saved.allocation_absent != observed.allocation_absent
        || saved.observer_absent != observed.observer_absent
        || saved.usage_absent != observed.usage_absent
        || !execution_same;
    NamespaceProgress {
        restart,
        prepare_indexes: restart || !indexes_ready,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DebtPage {
    Continue,
    Wait,
    Count(u64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures erasure_debt_page_rule(removed, action),
))]
pub fn debt_page(removed: Option<u64>) -> DebtPage {
    match removed {
        None => DebtPage::Wait,
        Some(0) => DebtPage::Continue,
        Some(count) => DebtPage::Count(count),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PageRead {
    Inspect,
    Advance,
    Save,
}

#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures erasure_page_read_rule(empty, complete, next),
))]
pub fn page_read(empty: bool, complete: bool) -> PageRead {
    match (empty, complete) {
        (false, _) => PageRead::Inspect,
        (true, true) => PageRead::Advance,
        (true, false) => PageRead::Save,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RecordRestart {
    NamespaceChanged,
    InventoryExpanded,
    LateReference,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RestartedRecordScan<P, S> {
    pub operation: usize,
    pub after: Option<P>,
    pub selector: Option<S>,
    pub billing_after: Option<P>,
    pub billing_checked: bool,
    pub rebuild_references: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(scan =>
    ensures erasure_record_restart_rule(cause, billing_after, billing_checked, scan),
))]
pub fn restart_record_scan<P, S>(
    cause: RecordRestart,
    billing_after: Option<P>,
    billing_checked: bool,
) -> RestartedRecordScan<P, S> {
    let namespaces = matches!(cause, RecordRestart::NamespaceChanged);
    RestartedRecordScan {
        operation: 0,
        after: None,
        selector: None,
        billing_after: if namespaces { billing_after } else { None },
        billing_checked: namespaces && billing_checked,
        rebuild_references: matches!(cause, RecordRestart::LateReference),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SelectorClass {
    pub indexed: bool,
    pub destructive: bool,
    pub reference: bool,
    pub proven_absent: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RecordSelector {
    pub confirm_page: bool,
    pub test_delete: bool,
    pub attribute_hold: bool,
    pub test_reference: bool,
    pub test_absence: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(selection =>
    ensures erasure_record_selector_rule(selector, page_indexed, selection),
))]
pub fn record_selector(selector: &SelectorClass, page_indexed: bool) -> RecordSelector {
    let same_pass = selector.indexed == page_indexed;
    RecordSelector {
        confirm_page: same_pass && (selector.destructive || selector.reference),
        test_delete: selector.destructive,
        attribute_hold: same_pass,
        test_reference: same_pass && selector.reference,
        test_absence: same_pass && selector.proven_absent,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum SelectorQuery {
    Confirm,
    Absence,
    Delete,
    Reference,
    HoldOwner,
    RemainingOwner,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SelectorObservation {
    pub selection: Option<RecordSelector>,
    pub matched: bool,
    pub context: usize,
}

#[cfg_attr(verus_keep_ghost, verus_spec(found =>
    ensures erasure_ordered_selector_rule(query, observations@, found),
))]
pub fn first_selector_match(
    query: SelectorQuery,
    observations: &[SelectorObservation],
) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= observations.len(),
            forall |i: int| 0 <= i < index ==> !selector_observes(query, #[trigger] observations@[i]),
        decreases observations.len() - index
    ))]
    while index < observations.len() {
        let row = &observations[index];
        let eligible = match (query, row.selection) {
            (SelectorQuery::RemainingOwner, _) => true,
            (SelectorQuery::Confirm, Some(selector)) => selector.confirm_page,
            (SelectorQuery::Absence, Some(selector)) => selector.test_absence,
            (SelectorQuery::Delete, Some(selector)) => selector.test_delete,
            (SelectorQuery::Reference, Some(selector)) => selector.test_reference,
            (SelectorQuery::HoldOwner, Some(selector)) => selector.attribute_hold,
            (_, None) => false,
        };
        if eligible && row.matched {
            return Some(row.context);
        }
        index += 1;
    }
    None
}

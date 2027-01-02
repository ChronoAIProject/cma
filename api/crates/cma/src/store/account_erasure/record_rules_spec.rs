verus! {

pub open spec fn erasure_cohort_rule(
    targets: usize, distinct: usize, empty_subject: bool, next: ErasureCohort,
) -> bool {
    let ready = targets == distinct && distinct <= 64 && !empty_subject;
    match next {
        ErasureCohort::Empty => targets == 0,
        ErasureCohort::Invalid => targets > 0 && !ready,
        ErasureCohort::CheckQualification => targets > 0 && ready,
    }
}

pub open spec fn erasure_claim_plan_rule(
    enabled: bool, qualified: bool, operations: Option<bool>, next: ErasureClaimPlan,
) -> bool {
    match next {
        ErasureClaimPlan::Prepare => !enabled || (qualified && operations == Some(true)),
        ErasureClaimPlan::Unqualified => enabled && !qualified,
        ErasureClaimPlan::ReadOperations => enabled && qualified && operations is None,
        ErasureClaimPlan::InvalidOperations => enabled && qualified && operations == Some(false),
    }
}

pub open spec fn erasure_claim_operations_rule(
    cohort: Seq<&str>, operations: Seq<ClaimOperation<'_>>, valid: bool,
) -> bool {
    valid == (cohort.len() == operations.len()
        && forall |i: int| 0 <= i < cohort.len()
            ==> (#[trigger] operations[i]).owner@ == cohort[i]@ && operations[i].valid_id)
}

pub open spec fn erasure_batch_completion_rule<E>(
    failure: Option<BatchFailure<E>>,
    progressed: bool,
    waiting: bool,
    completion: RecordBatchCompletion<E>,
) -> bool {
    match (failure, completion) {
        (None, RecordBatchCompletion::Complete) => true,
        (Some(error), RecordBatchCompletion::Failed(cause)) => !progressed && cause == error.cause,
        (Some(error), RecordBatchCompletion::Interrupted { cause, waiting: retained }) => {
            progressed && cause == error.cause && retained == (waiting || error.blocks)
        },
        _ => false,
    }
}

pub open spec fn erasure_record_route_rule(
    destructive: bool, execution: bool, qualified: bool, referenced: Option<bool>, route: RecordRoute,
) -> bool {
    match route {
        RecordRoute::CheckDelete => destructive && !execution,
        RecordRoute::EraseExecution => destructive && execution && qualified,
        RecordRoute::BlockExecution => destructive && execution && !qualified,
        RecordRoute::ReadReferences => !destructive && referenced is None,
        RecordRoute::Redact => !destructive && referenced == Some(true),
        RecordRoute::Keep => !destructive && referenced == Some(false),
    }
}

pub open spec fn erasure_page_admission_rule(
    collection: &str, destructive_or_reference: bool, confirmed: Option<bool>, action: PageAdmission,
) -> bool {
    let required = collection@ == "outbox_debts"@ || destructive_or_reference;
    match action {
        PageAdmission::ReadConfirmation => required && confirmed is None,
        PageAdmission::Apply => !required || confirmed == Some(true),
        PageAdmission::Wait => required && confirmed == Some(false),
    }
}

pub open spec fn erasure_record_prerequisite_rule(
    waiting: bool, billing_checked: bool, profiles_ready: bool, next: RecordPrerequisite,
) -> bool {
    match next {
        RecordPrerequisite::Wait => waiting,
        RecordPrerequisite::ReadBilling => !waiting && !billing_checked,
        RecordPrerequisite::ReadProfiles => !waiting && billing_checked && !profiles_ready,
        RecordPrerequisite::ReadPage => !waiting && billing_checked && profiles_ready,
    }
}

pub open spec fn erasure_page_progress_rule(
    waiting: bool, contested: bool, complete: bool, progressed: bool, untouched: usize,
    progress: PageProgress,
) -> bool {
    &&& progress.save_position == !(waiting || contested)
    &&& progress.advance == (!waiting && !contested && complete)
    &&& progress.read_next == (!waiting && !contested && !progressed && untouched < 64)
}

pub open spec fn erasure_namespace_progress_rule(
    saved: NamespaceReceipt, observed: NamespaceReceipt,
    execution_same: bool, indexes_ready: bool, progress: NamespaceProgress,
) -> bool {
    let same = saved.allocation_absent == observed.allocation_absent
        && saved.observer_absent == observed.observer_absent
        && saved.usage_absent == observed.usage_absent
        && execution_same;
    &&& progress.restart == !same
    &&& progress.prepare_indexes == !(same && indexes_ready)
}

pub open spec fn erasure_debt_page_rule(removed: Option<u64>, action: DebtPage) -> bool {
    match action {
        DebtPage::Wait => removed is None,
        DebtPage::Continue => removed == Some(0),
        DebtPage::Count(count) => count > 0 && removed == Some(count),
    }
}

pub open spec fn erasure_page_read_rule(empty: bool, complete: bool, next: PageRead) -> bool {
    match next {
        PageRead::Inspect => !empty,
        PageRead::Advance => empty && complete,
        PageRead::Save => empty && !complete,
    }
}

pub open spec fn erasure_record_restart_rule<P, S>(
    cause: RecordRestart, billing_after: Option<P>, billing_checked: bool, scan: RestartedRecordScan<P, S>,
) -> bool {
    &&& scan.operation == 0
    &&& scan.after is None
    &&& scan.selector is None
    &&& scan.billing_after == (if cause is NamespaceChanged { billing_after } else { None })
    &&& scan.billing_checked == (cause is NamespaceChanged && billing_checked)
    &&& scan.rebuild_references == (cause is LateReference)
}

pub open spec fn erasure_record_selector_rule(
    selector: &SelectorClass, page_indexed: bool, selection: RecordSelector,
) -> bool {
    &&& selection.confirm_page == (selector.indexed == page_indexed
        && (selector.destructive || selector.reference))
    &&& selection.test_delete == selector.destructive
    &&& selection.attribute_hold == (selector.indexed == page_indexed)
    &&& selection.test_reference == (selector.reference && selector.indexed == page_indexed)
    &&& selection.test_absence == (selector.proven_absent && selector.indexed == page_indexed)
}


pub open spec fn selector_reads_spec(query: SelectorQuery, selector: Option<RecordSelector>) -> bool {
    match selector {
        None => query is RemainingOwner,
        Some(selector) => match query {
            SelectorQuery::Confirm => selector.confirm_page,
            SelectorQuery::Absence => selector.test_absence,
            SelectorQuery::Delete => selector.test_delete,
            SelectorQuery::Reference => selector.test_reference,
            SelectorQuery::HoldOwner => selector.attribute_hold,
            SelectorQuery::RemainingOwner => true,
        },
    }
}

pub open spec fn selector_observes(query: SelectorQuery, row: SelectorObservation) -> bool {
    selector_reads_spec(query, row.selection) && row.matched
}

pub open spec fn erasure_ordered_selector_rule(
    query: SelectorQuery, rows: Seq<SelectorObservation>, found: Option<usize>,
) -> bool {
    match found {
        Some(context) => exists |index: int| 0 <= index < rows.len()
            && selector_observes(query, #[trigger] rows[index])
            && rows[index].context == context
            && (forall |i: int| 0 <= i < index ==> !selector_observes(query, #[trigger] rows[i])),
        None => forall |i: int| 0 <= i < rows.len() ==> !selector_observes(query, #[trigger] rows[i]),
    }
}

pub open spec fn cursor_largest_member(sizes: Seq<(&str, usize)>, count: int, index: int) -> bool {
    &&& 0 <= index < count <= sizes.len()
    &&& forall |i: int| 0 <= i < count ==> (#[trigger] sizes[i]).1 <= sizes[index].1
    &&& forall |i: int| index < i < count ==> (#[trigger] sizes[i]).1 < sizes[index].1
}

pub open spec fn cursor_matches_preferred(preferred: Option<&str>, subject: &str) -> bool {
    preferred matches Some(hint) && hint@ == subject@
}

pub open spec fn cursor_has_preferred_subject(sizes: Seq<(&str, usize)>, count: int, preferred: Option<&str>) -> bool {
    exists |i: int| 0 <= i < count && cursor_matches_preferred(preferred, (#[trigger] sizes[i]).0)
}

pub open spec fn cursor_members_within_limit(sizes: Seq<(&str, usize)>) -> bool {
    forall |i: int| 0 <= i < sizes.len() ==> (#[trigger] sizes[i]).1 <= MAX_MEMBER_BYTES
}

pub open spec fn erasure_cursor_capacity_rule(
    sizes: Seq<(&str, usize)>, total: usize, preferred: Option<&str>, result: ErasureCursorCapacity<'_>,
) -> bool {
    match result {
        ErasureCursorCapacity::Within => cursor_members_within_limit(sizes) && total <= MAX_CURSOR_BYTES,
        ErasureCursorCapacity::Member(subject) => exists |i: int| 0 <= i < sizes.len()
            && (#[trigger] sizes[i]).1 > MAX_MEMBER_BYTES && sizes[i].0@ == subject@
            && (forall |j: int| 0 <= j < i ==> (#[trigger] sizes[j]).1 <= MAX_MEMBER_BYTES),
        ErasureCursorCapacity::Cohort(subject) => {
            &&& cursor_members_within_limit(sizes)
            &&& total > MAX_CURSOR_BYTES
            &&& if cursor_has_preferred_subject(sizes, sizes.len() as int, preferred) {
                cursor_matches_preferred(preferred, subject)
            } else {
                exists |i: int| #[trigger] cursor_largest_member(sizes, sizes.len() as int, i)
                    && sizes[i].0@ == subject@
            }
        },
        ErasureCursorCapacity::MetadataTooLarge => sizes.len() == 0 && total > MAX_CURSOR_BYTES,
    }
}

}

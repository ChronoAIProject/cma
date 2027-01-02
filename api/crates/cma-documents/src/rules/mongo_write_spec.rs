verus! {

pub open spec fn document_attempts_result(result: [u32; 5]) -> bool {
    result@ == seq![0u32, 1u32, 2u32, 3u32, 4u32]
}

pub open spec fn write_failure_result(failure: WriteFailure, result: Result<(), DocumentError>) -> bool {
    &&& (result == Ok(())) == (failure == (WriteFailure::Driver { confirmed_retry: true }))
    &&& (failure == (WriteFailure::Driver { confirmed_retry: false })) ==> result == Err(DocumentError::Unavailable)
    &&& match failure {
        WriteFailure::Domain(error) => result == Err(error),
        WriteFailure::Driver { .. } => true,
    }
}

pub open spec fn document_write_action_result(
    staged: Result<bool, WriteFailure>,
    result: DocumentWriteAction,
) -> bool {
    &&& (result is Commit) == (staged == Ok(true))
    &&& (result is AbortAndRetry) == (staged == Err(WriteFailure::Driver { confirmed_retry: true }))
    &&& staged == Ok(false) ==> result == DocumentWriteAction::AbortAndReturn(Ok(false))
    &&& staged == Err(WriteFailure::Driver { confirmed_retry: false })
        ==> result == DocumentWriteAction::AbortAndReturn(Err(DocumentError::Unavailable))
    &&& match staged {
        Err(WriteFailure::Domain(error)) => result == DocumentWriteAction::AbortAndReturn(Err(error)),
        _ => true,
    }
}

pub open spec fn document_cas_result(
    document: &str, owner: &str, expected_revision: i64, result: DocumentCas,
) -> bool {
    &&& result.document@ == document@
    &&& result.owner@ == owner@
    &&& result.expected_revision == expected_revision
}

pub open spec fn owner_fence_result(owner_hash: &str, guard: OwnerFenceGuard, result: OwnerFence) -> bool {
    &&& result.owner_hash@ == owner_hash@
    &&& result.increment == 1
    &&& (result.schema == Some(1)) == (guard is Publication)
    &&& match guard {
        OwnerFenceGuard::Publication => result.expected_fence is None,
        OwnerFenceGuard::Settlement => result.expected_fence is None && result.schema is None,
        OwnerFenceGuard::Deletion(fence) => result.expected_fence == Some(fence) && result.schema is None,
    }
}

pub open spec fn tombstone_version_result(version: Option<i64>, result: bool) -> bool {
    result == (version == Some(2))
}

pub open spec fn publication_binding_result(
    namespace: bool, flag_present: bool, flag: Option<bool>, result: Result<bool, DocumentError>,
) -> bool {
    &&& (result == Ok(true)) == (namespace || flag_present && flag == Some(true))
    &&& (result == Ok(false)) == (!namespace && (!flag_present || flag == Some(false)))
    &&& (result == Err(DocumentError::Corrupt)) == (!namespace && flag_present && flag is None)
    &&& (result is Ok || result == Err(DocumentError::Corrupt))
}

pub open spec fn missing_source_marker_result(fenced: bool, result: Result<(), DocumentError>) -> bool {
    result == if fenced { Err(DocumentError::Corrupt) } else { Ok(()) }
}

pub open spec fn grant_selector_result(
    metadata: &super::DocumentView, revision: u64, recipient: &str,
    result: Result<GrantWrite, DocumentError>,
) -> bool {
    &&& (result == Err(DocumentError::Corrupt)) == (revision > i64::MAX as u64)
    &&& match result {
        Err(_) => revision > i64::MAX as u64,
        Ok(plan) => {
            &&& plan.document.document@ == metadata.id@
            &&& plan.document.owner@ == metadata.owner_subject@
            &&& plan.document.expected_revision as int == revision as int
            &&& plan.recipient@ == recipient@
        },
    }
}

pub open spec fn ready_ledger_result(ready: bool, result: Result<(), DocumentError>) -> bool {
    result == if ready { Ok(()) } else { Err(DocumentError::Unavailable) }
}

pub open spec fn deletion_obligation_revision_result(revision: u64, result: Result<i64, DocumentError>) -> bool {
    &&& (result is Ok) == (revision <= i64::MAX as u64)
    &&& result is Ok ==> result->Ok_0 as int == revision as int
    &&& (result == Err(DocumentError::Capacity)) == (revision > i64::MAX as u64)
}
pub open spec fn publication_marker_write_result<T>(
    row: Option<(T, bool)>, fenced: bool, result: Result<MarkerWrite<T>, DocumentError>,
) -> bool {
    &&& (result == Ok(MarkerWrite::Keep)) == (row is Some && row->Some_0.1 && !fenced)
    &&& (result == Ok(MarkerWrite::InsertLegacy)) == (row is None && !fenced)
    &&& (result == Err(DocumentError::Corrupt)) == (row is None && fenced)
    &&& match row {
        Some((row, exact)) => (!exact || fenced) ==> result == Ok(MarkerWrite::Publish(row)),
        None => true,
    }
}

pub closed spec fn deletion_written(stage: DeletionWrite) -> bool {
    stage.0
}

pub closed spec fn deletion_lookup_selection<'a>(stage: DeletionLookup<'a>) -> DocumentCas<'a> {
    stage.0
}

pub closed spec fn deletion_replacement_selection<'a>(stage: DeletionReplacement<'a>) -> DocumentCas<'a> {
    stage.0
}

pub closed spec fn document_attempt_schedule<Operation>(plan: &DocumentAttemptPlan<Operation>) -> [u32; 5] {
    plan.attempts
}

pub closed spec fn document_attempt_exhaustion<Operation>(plan: &DocumentAttemptPlan<Operation>) -> DocumentError {
    plan.exhausted
}

pub open spec fn deletion_attempt_plan_result(plan: DocumentAttemptPlan<DeletionAttempts>) -> bool {
    &&& document_attempts_result(document_attempt_schedule(&plan))
    &&& document_attempt_exhaustion(&plan) == DocumentError::Unavailable
}

pub open spec fn grant_attempt_plan_result(plan: DocumentAttemptPlan<GrantAttempts>) -> bool {
    &&& document_attempts_result(document_attempt_schedule(&plan))
    &&& document_attempt_exhaustion(&plan) == DocumentError::Conflict
}

pub open spec fn source_commit_attempt_plan_result(plan: DocumentAttemptPlan<SourceCommitAttempts>) -> bool {
    &&& document_attempts_result(document_attempt_schedule(&plan))
    &&& document_attempt_exhaustion(&plan) == DocumentError::Unavailable
}

pub open spec fn deletion_owner_fence_result(owner: &str, observed_fence: i64, result: OwnerFence) -> bool {
    &&& result.owner_hash@ == owner@
    &&& result.increment == 1
    &&& result.schema is None
    &&& result.expected_fence == Some(observed_fence)
}

pub open spec fn publication_owner_fence_result(owner: &str, result: OwnerFence) -> bool {
    &&& result.owner_hash@ == owner@
    &&& result.increment == 1
    &&& result.schema == Some(1)
    &&& result.expected_fence is None
}

pub open spec fn deletion_commit_result(
    state: CommitState, result: Result<CommitAction<bool>, DocumentError>,
) -> bool {
    super::transactions::commit_action_result(state, UncertainCommit::Reconcile, true, result)
}

pub open spec fn grant_commit_result(
    failure: Option<GrantCommitFailure>, result: Result<Option<bool>, DocumentError>,
) -> bool {
    let confirmed_retry = failure is Some
        && !failure->Some_0.unknown && failure->Some_0.transient;
    &&& (result == Ok(Some(true))) == (failure is None)
    &&& (result == Ok(None)) == confirmed_retry
    &&& (result == Err(DocumentError::Unavailable)) == (failure is Some && !confirmed_retry)
}

pub open spec fn source_commit_outcome_result(
    state: CommitState, result: Result<CommitAction<bool>, DocumentError>,
) -> bool {
    super::transactions::commit_action_result(state, UncertainCommit::Reconcile, true, result)
}

pub open spec fn tombstone_audit_result<T, U>(
    pair: (T, U), exact: bool, result: Result<Option<(T, U)>, DocumentError>,
) -> bool {
    &&& (result == Ok(Some(pair))) == exact
    &&& (result == Err(DocumentError::Corrupt)) == !exact
}

pub open spec fn deletion_after_owner_result(
    matched: u64, id: &str, owner: &str, revision: u64, result: Result<DeletionLookup, DocumentError>,
) -> bool {
    &&& (result == Err(DocumentError::Conflict)) == (matched != 1)
    &&& (result == Err(DocumentError::Corrupt)) == (matched == 1 && revision > i64::MAX as u64)
    &&& (result is Ok) == (matched == 1 && revision <= i64::MAX as u64)
    &&& result is Ok ==> document_cas_result(id, owner, revision as i64, deletion_lookup_selection(result->Ok_0))
}

pub open spec fn deletion_after_lookup_result<T>(
    lookup: DeletionLookup, live: Option<T>, result: Result<(DeletionReplacement, T), DeletionWrite>,
) -> bool {
    &&& (result is Ok) == (live is Some)
    &&& result is Ok ==> result->Ok_0.1 == live->Some_0
        && deletion_replacement_selection(result->Ok_0.0) == deletion_lookup_selection(lookup)
    &&& result is Err ==> !deletion_written(result->Err_0)
}

pub open spec fn deletion_after_replacement_result(
    matched: u64, result: Result<DeletionObligation, DeletionWrite>,
) -> bool {
    &&& (result is Ok) == (matched != 0)
    &&& result is Err ==> !deletion_written(result->Err_0)
}

pub open spec fn deletion_after_insert_result<E>(
    inserted: Result<(), E>, result: Result<DeletionWrite, E>,
) -> bool {
    &&& (result is Ok) == (inserted is Ok)
    &&& (result is Ok) ==> deletion_written(result->Ok_0)
    &&& (inserted is Err) ==> result == Err(inserted->Err_0)
}

pub closed spec fn grant_replacement_selection<'a>(stage: GrantReplacement<'a>) -> DocumentCas<'a> {
    stage.0
}

pub open spec fn grant_recipient_write_result(
    plan: DocumentCas, erasing: bool, result: Result<GrantReplacement, DocumentError>,
) -> bool {
    &&& (result == Err(DocumentError::ShareRecipientUnavailable)) == erasing
    &&& (result is Ok) == !erasing
    &&& result is Ok ==> grant_replacement_selection(result->Ok_0) == plan
}

pub open spec fn grant_replacement_result(matched: u64, result: bool) -> bool {
    result == (matched == 1)
}

pub open spec fn publication_namespace_result(
    installed: bool, flag_present: bool, stored: Option<bool>,
    namespace: Option<&str>, result: Result<Option<&str>, DocumentError>,
) -> bool {
    let bound = installed || flag_present && stored == Some(true);
    let invalid = !installed && flag_present && stored is None;
    if invalid {
        result == Err(DocumentError::Corrupt)
    } else if bound && namespace is None {
        result == Err(DocumentError::Unavailable)
    } else {
        result == Ok(if bound { namespace } else { None })
    }
}

pub open spec fn deletion_written_result(stage: DeletionWrite, result: bool) -> bool {
    result == deletion_written(stage)
}

pub open spec fn deletion_lookup_selection_result<'a>(stage: DeletionLookup<'a>, result: DocumentCas<'a>) -> bool {
    result == deletion_lookup_selection(stage)
}

pub open spec fn deletion_replacement_selection_result<'a>(stage: DeletionReplacement<'a>, result: DocumentCas<'a>) -> bool {
    result == deletion_replacement_selection(stage)
}

pub open spec fn document_attempt_schedule_result<Operation>(plan: &DocumentAttemptPlan<Operation>, result: [u32; 5]) -> bool {
    result == document_attempt_schedule(plan)
}

pub open spec fn document_attempt_exhaustion_result<Operation>(plan: &DocumentAttemptPlan<Operation>, result: DocumentError) -> bool {
    result == document_attempt_exhaustion(plan)
}

pub open spec fn grant_replacement_selection_result<'a>(stage: GrantReplacement<'a>, result: DocumentCas<'a>) -> bool {
    result == grant_replacement_selection(stage)
}
}

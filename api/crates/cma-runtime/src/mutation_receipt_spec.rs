use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn code_byte(b: u8) -> bool {
    97 <= b <= 122 || 48 <= b <= 57 || b == 95
}

pub open spec fn outcome_state_rule(outcome: Outcome<'_>, result: i64) -> bool {
    &&& (result == 2 <==> outcome is Completed)
    &&& (result == 3 <==> outcome is Failed || outcome is PreBindingRefused)
    &&& (result == 4 <==> outcome is Indeterminate)
}

pub open spec fn journal_state_rule(status: JournalStatus, result: i64) -> bool {
    &&& (result == 1 <==> status is Started)
    &&& (result == 2 <==> status is Completed)
    &&& (result == 3 <==> status is Failed)
    &&& (result == 4 <==> status is Indeterminate)
}

pub open spec fn stored_status_rule(persisted: i64, decoded: Option<i64>, result: bool) -> bool {
    result <==> (decoded == Some(persisted) || (decoded is None && persisted == 0))
}

pub open spec fn retained_outcome_rule(state: i64, decoded: Option<i64>, result: bool) -> bool {
    result <==> (decoded is None || decoded == Some(state))
}

pub open spec fn finish_check_rule(prior: Outcome<'_>, next: Outcome<'_>, result: ReplayCheck) -> bool {
    let prior_error = match prior {
        Outcome::Completed => None,
        Outcome::Failed(c,d) | Outcome::PreBindingRefused(c,d) | Outcome::Indeterminate(c,d) => Some((c@, d@)),
    };
    let next_error = match next {
        Outcome::Completed => None,
        Outcome::Failed(c,d) | Outcome::PreBindingRefused(c,d) | Outcome::Indeterminate(c,d) => Some((c@, d@)),
    };
    let same_error = prior_error == next_error;
    let provenance = same_error && prior is PreBindingRefused && next is PreBindingRefused;
    let accepted = same_error && (
        (next is Failed && !(prior is Indeterminate)) ||
        (prior is Indeterminate && next is Indeterminate)
    );
    let receipt = prior is Completed && next is Completed;
    &&& (result is CompareReceipt <==> receipt)
    &&& (result is CompareProvenance <==> provenance)
    &&& (result is Accept <==> accepted)
    &&& (result is Reject <==> !(accepted || provenance || receipt))
}

pub open spec fn started_receipt_rule(state: i64, result: bool) -> bool {
    result <==> state == 1
}

pub open spec fn completion_plan_rule(state: i64, incoming: i64, descendants: Descendants, result: Completion) -> bool {
    let ranked = state == 1 && (incoming == 2 || incoming == 3);
    let restore = state == 1 && incoming == 2 && descendants is ActivateOnSuccess;
    &&& (result is ComparePrior <==> state != 1)
    &&& (result is Persist <==> state == 1 && !ranked)
    &&& (result is RankAndEvict <==> ranked && !restore)
    &&& (result is RankUnblockAndEvict <==> restore)
}

pub open spec fn fits_column_rule(column: Encoded, length: usize, result: bool) -> bool {
    result <==> (length <= 65536 || (column is Outcome && length <= 1048576))
}

pub open spec fn failure_fields_rule(code: &[u8], detail_chars: usize, result: bool) -> bool {
    result <==> (1 <= code@.len() <= 128 && detail_chars <= 1024
        && forall|i: int| 0 <= i < code@.len() ==> code_byte(#[trigger] code@[i]))
}

pub open spec fn budget_action_rule(version: i64, finishing: Option<bool>, result: BudgetAction) -> bool {
    &&& (result is Historical <==> version == 2)
    &&& (result is Reserve <==> version != 2 && finishing is None)
    &&& (result is Finish <==> version != 2 && finishing == Some(true))
    &&& (result is Reject <==> version != 2 && finishing == Some(false))
}

pub open spec fn debit_applied_rule(rows: usize, result: bool) -> bool {
    result <==> 0 < rows < 2
}

pub open spec fn indexed_operation_key_rule(stored_id: &str, requested_id: &str, stored_scope: u64, requested_scope: u64, result: bool) -> bool {
    result <==> (stored_id@ == requested_id@ && stored_scope == requested_scope)
}

pub open spec fn same_fence_rule(a: FenceView<'_>, b: FenceView<'_>, result: bool) -> bool {
    result <==> (a.store_id@ == b.store_id@
        && a.generation == b.generation
        && a.workspace_id@ == b.workspace_id@
        && a.slot_id@ == b.slot_id@
        && a.operation@ == b.operation@
        && a.fenced_at == b.fenced_at
        && a.originating_fence == b.originating_fence
        && a.sandbox_barrier == b.sandbox_barrier
        && a.workspace_barrier == b.workspace_barrier
        && a.admission_rank == b.admission_rank)
}

pub open spec fn same_record_rule(a: RecordView<'_>, b: RecordView<'_>, result: bool) -> bool {
    result <==> (a.version == b.version
        && a.sandbox_id@ == b.sandbox_id@
        && a.runtime_generation == b.runtime_generation
        && a.operation_id@ == b.operation_id@
        && a.request_sha256@ == b.request_sha256@
        && a.payload_sha256@ == b.payload_sha256@
        && a.status == b.status
        && match (a.failure, b.failure) {
            (Some(x), Some(y)) => (x.0@, x.1@, x.2) == (y.0@, y.1@, y.2),
            _ => a.failure is None && b.failure is None,
        })
}

}

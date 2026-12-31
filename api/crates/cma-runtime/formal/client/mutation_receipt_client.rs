use cma_runtime::admission::{Descendants, JournalStatus};
use cma_runtime::mutation_receipt::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_outcome_state(outcome: Outcome<'_>) {
    let result = outcome_state(outcome);
    let refusal = outcome_state(Outcome::PreBindingRefused("deny", ""));
    let unknown = outcome_state(Outcome::Indeterminate("lost", ""));
    assert(refusal == 3 && unknown == 4 && (2 <= result <= 4) && (result == 2 ==> outcome is Completed)); // checks outcome_state_rule with mutation_receipt_client::check_outcome_state in mutation_receipt::receipt_transition_boundaries
}

pub fn check_journal_state(status: JournalStatus) {
    let result = journal_state(status);
    let started = journal_state(JournalStatus::Started);
    let failed = journal_state(JournalStatus::Failed);
    assert(started == 1 && failed == 3 && (1 <= result <= 4) && (result == 1 ==> status is Started)); // checks journal_state_rule with mutation_receipt_client::check_journal_state in mutation_receipt::receipt_transition_boundaries
}

pub fn check_stored_status(persisted: i64, decoded: Option<i64>) {
    let result = stored_status(persisted, decoded);
    let reserved = stored_status(0, None);
    let lost = stored_status(1, None);
    let mismatched = stored_status(2, Some(3));
    assert(reserved && !lost && !mismatched && (result && decoded is Some ==> decoded == Some(persisted))); // checks stored_status_rule with mutation_receipt_client::check_stored_status in mutation_receipt::receipt_transition_boundaries
}

pub fn check_retained_outcome(state: i64, decoded: Option<i64>) {
    let result = retained_outcome(state, decoded);
    let pending = retained_outcome(1, None);
    let stale = retained_outcome(1, Some(2));
    let older = retained_outcome(3, None);
    assert(pending && older && !stale && (result && decoded is Some ==> decoded->Some_0 == state)); // checks retained_outcome_rule with mutation_receipt_client::check_retained_outcome in mutation_receipt::receipt_transition_boundaries
}

pub fn check_finish_check(prior: Outcome<'_>, next: Outcome<'_>) {
    let result = finish_check(prior, next);
    let refused = Outcome::PreBindingRefused("busy", "held");
    let failure = Outcome::Failed("busy", "held");
    let fallback = finish_check(refused, failure);
    let backwards = finish_check(failure, refused);
    let evidence = finish_check(refused, refused);
    let changed = finish_check(refused, Outcome::Failed("busy", "other"));
    let ok = finish_check(Outcome::Completed, Outcome::Completed);
    proof { reveal_strlit("held"); reveal_strlit("other"); }
    assert(changed is Reject && ok is CompareReceipt && fallback is Accept && backwards is Reject && evidence is CompareProvenance && (result is Accept ==> !(next is PreBindingRefused) && !(next is Completed))); // checks finish_check_rule with mutation_receipt_client::check_finish_check in mutation_receipt::receipt_transition_boundaries
}

pub fn check_started_receipt(state: i64) {
    let result = started_receipt(state);
    let pending = started_receipt(1);
    let unknown = started_receipt(4);
    assert(pending && !unknown && (result == (state == 1))); // checks started_receipt_rule with mutation_receipt_client::check_started_receipt in mutation_receipt::receipt_transition_boundaries
}

pub fn check_completion_plan(state: i64, incoming: i64, descendants: Descendants) {
    let result = completion_plan(state, incoming, descendants);
    let published = completion_plan(1, 2, Descendants::ActivateOnSuccess);
    let refused = completion_plan(1, 3, Descendants::ActivateOnSuccess);
    let uncertain = completion_plan(1, 4, Descendants::Preserve);
    let replay = completion_plan(2, 2, Descendants::Preserve);
    assert(published is RankUnblockAndEvict && refused is RankAndEvict && uncertain is Persist && replay is ComparePrior && (result is RankUnblockAndEvict ==> state == 1 && incoming == 2 && descendants is ActivateOnSuccess)); // checks completion_plan_rule with mutation_receipt_client::check_completion_plan in mutation_receipt::receipt_transition_boundaries
}

pub fn check_fits_column(column: Encoded, length: usize) {
    let result = fits_column(column, length);
    let key_limit = fits_column(Encoded::Identity, 65536);
    let key_over = fits_column(Encoded::Identity, 65537);
    let limit = fits_column(Encoded::Outcome, 1048576);
    let over = fits_column(Encoded::Outcome, 1048577);
    assert(key_limit && !key_over && limit && !over && (result && length > 65536 ==> column is Outcome && length < 1048577)); // checks fits_column_rule with mutation_receipt_client::check_fits_column in mutation_receipt::receipt_transition_boundaries
}

pub fn check_failure_fields(code: &[u8], detail_chars: usize) {
    let result = failure_fields(code, detail_chars);
    let allowed = [97u8];
    let valid = failure_fields(&allowed, 1024);
    assert forall|i: int| 0 <= i < allowed@.len() implies code_byte(#[trigger] allowed@[i]) by { assert(i == 0); }
    let capital = [65u8];
    let upper = failure_fields(&capital, 1);
    assert(!code_byte(capital@[0]));
    let overflow = failure_fields(b"x", 1025);
    assert(valid && !upper && !overflow && (result ==> detail_chars <= 1024 && 1 <= code@.len() <= 128)); // checks failure_fields_rule with mutation_receipt_client::check_failure_fields in mutation_receipt::receipt_transition_boundaries
}

pub fn check_budget_action(version: i64, finishing: Option<bool>) {
    let result = budget_action(version, finishing);
    let historical = budget_action(2, Some(false));
    let invalid = budget_action(3, Some(false));
    let terminal = budget_action(3, Some(true));
    let reserve = budget_action(3, None);
    assert(historical is Historical && invalid is Reject && terminal is Finish && reserve is Reserve && (result is Finish ==> version != 2 && finishing == Some(true))); // checks budget_action_rule with mutation_receipt_client::check_budget_action in mutation_receipt::receipt_transition_boundaries
}

pub fn check_debit_applied(rows: usize) {
    let result = debit_applied(rows);
    let empty = debit_applied(0);
    let one = debit_applied(1);
    let many = debit_applied(2);
    assert(!empty && one && !many && (result ==> rows == 1)); // checks debit_applied_rule with mutation_receipt_client::check_debit_applied in mutation_receipt::receipt_transition_boundaries
}

pub fn check_indexed_operation_key(stored_id: &str, requested_id: &str, stored_scope: u64, requested_scope: u64) {
    let result = indexed_operation_key(stored_id, requested_id, stored_scope, requested_scope);
    let binding = 1u64;
    let other = 10u64;
    let same = indexed_operation_key("a", "a", binding, binding);
    let foreign = indexed_operation_key("a", "a", binding, other);
    proof { reveal_strlit("a"); }
    assert(same && !foreign && (result ==> stored_id@ == requested_id@ && stored_scope == requested_scope)); // checks indexed_operation_key_rule with mutation_receipt_client::check_indexed_operation_key in mutation_receipt::receipt_transition_boundaries
}

pub fn check_same_fence(a: FenceView<'_>, b: FenceView<'_>) {
    let sample = FenceView { store_id: "", generation: 1, workspace_id: "", slot_id: "", operation: "", fenced_at: 1, originating_fence: 1, sandbox_barrier: 1, workspace_barrier: 1, admission_rank: 1 };
    let changed = FenceView { admission_rank: 2, ..sample };
    let exact = same_fence(sample, sample);
    let different = same_fence(sample, changed);
    let result = same_fence(a, b);
    assert(exact && !different && (result ==> a.admission_rank == b.admission_rank)); // checks same_fence_rule with mutation_receipt_client::check_same_fence in mutation_receipt::receipt_transition_boundaries
}

pub fn check_same_record(a: RecordView<'_>, b: RecordView<'_>) {
    let sample = RecordView { version: 1, sandbox_id: "", runtime_generation: None, operation_id: "", request_sha256: "", payload_sha256: "", status: 1, failure: None };
    let changed = RecordView { status: 2, ..sample };
    let exact = same_record(sample, sample);
    let different = same_record(sample, changed);
    let result = same_record(a, b);
    assert(exact && !different && (result ==> a.status == b.status)); // checks same_record_rule with mutation_receipt_client::check_same_record in mutation_receipt::receipt_transition_boundaries
}

}

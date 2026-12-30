use cma_documents::rules::mongo_quota::*;
use cma_documents::rules::{DocumentError, DocumentSourceReservation};
use vstd::prelude::*;

verus! {

pub fn check_quota_read(enabled: bool, present: Option<bool>) {
    let step = quota_read(enabled, present);
    let disabled = quota_read(false, Some(true));
    let ready = quota_read(true, Some(true));
    let missing = quota_read(true, Some(false));
    let before = quota_read(true, None);
    assert((step is ReadOwner) == (enabled && present == Some(true)) && disabled is Disabled && ready is ReadOwner && missing is NotReady && before is ReadActivation); // checks quota_read_result with mongo_quota_client::check_quota_read in mongo_ledger_scope_and_debit
}

pub fn check_quota_observed_usage(usage: [u64; 3]) {
    let present = quota_observed_usage(Some(Ok(usage)));
    let absent = quota_observed_usage(None);
    let corrupt = quota_observed_usage(Some(Err(DocumentError::Corrupt)));
    assert(present is Ok && present->Ok_0@ == usage@ && absent is Ok && absent->Ok_0@ == seq![0u64, 0u64, 0u64] && corrupt == Err(DocumentError::Corrupt)); // checks quota_observed_usage_result with mongo_quota_client::check_quota_observed_usage in mongo_ledger_scope_and_debit
}

pub fn check_quota_bound_generation(configured: bool, namespace: bool, present: bool, flag: Option<bool>) {
    let selected = quota_bound_generation(configured, namespace, present, flag);
    let on = quota_bound_generation(true, false, true, None);
    let malformed = quota_bound_generation(false, false, true, None);
    let held = quota_bound_generation(false, true, false, None);
    let ghost generation = configured || present && flag == Some(true);
    let ghost available = configured || !present || flag is Some;
    assert((available ==> selected == Ok((generation, generation || namespace))) && on == Ok((true, true)) && malformed == Err(DocumentError::Corrupt) && held == Ok((false, true))); // checks quota_bound_generation_result with mongo_quota_client::check_quota_bound_generation in mongo_ledger_scope_and_debit
}

pub fn check_quota_attempt_budget() {
    let attempts = quota_attempt_budget();
    assert(attempts == 32); // checks quota_attempt_budget_result with mongo_quota_client::check_quota_attempt_budget in mongo_ledger_scope_and_debit
}

pub fn check_quota_retry_delay(attempt: u64) {
    let delay = quota_retry_delay(attempt);
    let first = quota_retry_delay(0);
    let limit = quota_retry_delay(15);
    let beyond = quota_retry_delay(16);
    assert(delay > 0 && delay <= 16 && (attempt < 15 ==> delay as int == attempt as int + 1) && first == 1 && limit == 16 && beyond == 16); // checks quota_retry_delay_result with mongo_quota_client::check_quota_retry_delay in mongo_ledger_scope_and_debit
}

pub fn check_owner_admission(source: &DocumentSourceReservation) {
    let plan = owner_admission(source);
    assert(plan.owner@ == source.owner_hash@ && plan.document@ == source.document_id@ && plan.digest@ == source.sha256@ && plan.fence_increment == 1 && plan.initial_usage@ == seq![0i64, 0i64, 0i64] && plan.schema == 1); // checks owner_admission_result with mongo_quota_client::check_owner_admission in mongo_ledger_scope_and_debit
}

pub fn check_charge_range(source: &DocumentSourceReservation) {
    let plan = charge_range(source);
    assert(plan.owner@ == source.owner_hash@ && plan.document@ == source.document_id@ && plan.kind@ == "object"@ && plan.end_suffix@ == "g"@ && plan.start_operator@ == "$gte"@ && plan.end_operator@ == "$lt"@); // checks charge_range_result with mongo_quota_client::check_charge_range in mongo_ledger_scope_and_debit
}

pub fn check_publication_slot(source: &DocumentSourceReservation) {
    let plan = publication_slot(source);
    assert(plan.owner@ == source.owner_hash@ && plan.document@ == source.document_id@ && plan.kind@ == "document_publication"@ && plan.schema == 1); // checks publication_slot_result with mongo_quota_client::check_publication_slot in mongo_ledger_scope_and_debit
}

pub fn check_settlement_owner(source: &DocumentSourceReservation, active: bool, other: bool, slot: bool)
    requires source.bytes <= i64::MAX as u64,
{
    let possible = settlement_owner(source, 1, active, other, slot);
    let refused = settlement_owner(source, 0, false, false, true);
    let final_slot = settlement_owner(source, 1, false, false, true);
    let still_used = settlement_owner(source, 1, false, true, true);
    let ghost exact = possible is Ok && possible->Ok_0.owner@ == source.owner_hash@
        && possible->Ok_0.delete_document == (!active && !other && slot)
        && possible->Ok_0.bytes as int == source.bytes as int
        && possible->Ok_0.changes@[1] as int == -(source.bytes as int) && possible->Ok_0.sufficient_operator@ == "$gte"@;
    assert(exact && refused is Err && refused->Err_0 == DocumentError::Corrupt && final_slot->Ok_0.delete_document && final_slot->Ok_0.changes@[0] == -1 && !still_used->Ok_0.delete_document && still_used->Ok_0.changes@[0] == 0); // checks settlement_owner_result with mongo_quota_client::check_settlement_owner in mongo_ledger_scope_and_debit
}

pub fn check_grant_retry_delay(attempt: u32, seed: u64) {
    let delay = grant_retry_delay(attempt, seed);
    let first = grant_retry_delay(0, 12);
    let earliest = grant_retry_delay(1, 0);
    let wrapped = grant_retry_delay(1, 0x8000_0000_0000_0000);
    let latest = grant_retry_delay(4, 0xf000_0000_0000_0000);
    let refused = grant_retry_delay(5, 0);
    proof {
        assert(0u64 & 15u64 == 0) by (bit_vector);
        assert(((0x8000_0000_0000_0000u64 << 1u32) | (0x8000_0000_0000_0000u64 >> 63u32)) & 15u64 == 1) by (bit_vector);
        assert(((0xf000_0000_0000_0000u64 << 4u32) | (0xf000_0000_0000_0000u64 >> 60u32)) & 15u64 == 15) by (bit_vector);
    }
    assert((delay is Some) == (1 <= attempt && attempt <= 4) && first is None && earliest == Some(10) && wrapped == Some(11) && latest == Some(95) && refused is None); // checks grant_retry_delay_result with mongo_quota_client::check_grant_retry_delay in mongo_ledger_scope_and_debit
}

pub fn check_quota_attempt_action(error: DocumentError) {
    let transient = quota_attempt_action(QuotaAttemptError::BodyDriver { retryable: true });
    let driver = quota_attempt_action(QuotaAttemptError::BodyDriver { retryable: false });
    let domain = quota_attempt_action(QuotaAttemptError::BodyDomain(error));
    let unknown = quota_attempt_action(QuotaAttemptError::Commit { retryable: false, unknown: true });
    let permanent = quota_attempt_action(QuotaAttemptError::Commit { retryable: false, unknown: false });
    let confirmed = quota_attempt_action(QuotaAttemptError::Commit { retryable: true, unknown: false });
    let ghost body = transient is AbortAndRetry && driver == QuotaAttemptAction::AbortAndReturn(DocumentError::Unavailable)
        && domain == QuotaAttemptAction::AbortAndReturn(error);
    assert(body && unknown is AbortAndRetry && permanent == QuotaAttemptAction::Return(DocumentError::Unavailable) && confirmed is AbortAndRetry); // checks quota_attempt_action_result with mongo_quota_client::check_quota_attempt_action in mongo_ledger_scope_and_debit
}

}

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
    let budget = quota_attempt_budget();
    assert(budget.attempts == 32 && budget.exhausted == DocumentError::Unavailable); // checks quota_attempt_budget_result with mongo_quota_client::check_quota_attempt_budget in mongo_ledger_scope_and_debit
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

pub fn check_grant_retry_delay(attempt: u32, seed: u64) {
    let delay = grant_retry_delay(attempt, seed);
    let first = grant_retry_delay(0, 12);
    let earliest = grant_retry_delay(1, 0);
    let wrapped = grant_retry_delay(1, 0x8000_0000_0000_0000);
    let latest = grant_retry_delay(4, 0xf000_0000_0000_0000);
    let refused = grant_retry_delay(5, 0);
    proof {
        assert(0int / 9_223_372_036_854_775_808int == 0);
        assert(9_223_372_036_854_775_808int / 9_223_372_036_854_775_808int == 1);
        assert(17_293_822_569_102_704_640int / 1_152_921_504_606_846_976int == 15);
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

pub fn check_generation_probe(enabled: bool) {
    let selected = generation_probe(enabled);
    let on = generation_probe(true);
    let off = generation_probe(false);
    assert((selected is Read) == enabled && on is Read && off is Skip); // checks generation_probe_result with mongo_quota_client::check_generation_probe in mongo_ledger_scope_and_debit
}

pub fn check_reservation_generation_write() {
    let malformed = reservation_generation_write(true, GenerationObservation::Read(Err(DocumentError::Corrupt)));
    let skipped = reservation_generation_write(true, GenerationObservation::Skipped);
    let absent = reservation_generation_write(true, GenerationObservation::Read(Ok(false)));
    let present = reservation_generation_write(true, GenerationObservation::Read(Ok(true)));
    let disabled = reservation_generation_write(false, GenerationObservation::Skipped);
    assert(malformed == Err(DocumentError::Corrupt) && skipped == Err(DocumentError::Corrupt) && absent == Ok(true) && present == Ok(false) && disabled == Ok(false)); // checks reservation_generation_write_result with mongo_quota_client::check_reservation_generation_write in mongo_ledger_scope_and_debit
}

pub fn check_document_charge_probe(object: Option<bool>) {
    let selected = document_charge_probe(object);
    let absent = document_charge_probe(None);
    let conflict = document_charge_probe(Some(false));
    assert((selected is Read) == (object is None) && absent is Read && conflict is Skip); // checks document_charge_probe_result with mongo_quota_client::check_document_charge_probe in mongo_ledger_scope_and_debit
}


pub fn check_quota_binding_plan(configured: bool, installed: bool, name: Option<&str>) {
    let selected = quota_binding_plan(configured, installed, true, None, name);
    let legacy = quota_binding_plan(false, false, false, None, Some("bucket"));
    let installed_only = quota_binding_plan(false, true, false, None, None);
    let configured_first = quota_binding_plan(true, false, true, None, Some("bucket"));
    let ghost binding = if configured && name is Some {
        selected is Ok && selected->Ok_0.namespace == name && selected->Ok_0.generation_writes
    } else if configured {
        selected == Err(DocumentError::Unavailable)
    } else {
        selected == Err(DocumentError::Corrupt)
    };
    assert(binding && legacy is Ok && legacy->Ok_0.namespace is None && installed_only == Err(DocumentError::Unavailable) && configured_first is Ok && configured_first->Ok_0.namespace->Some_0@ == "bucket"@); // checks quota_binding_plan_result with mongo_quota_client::check_quota_binding_plan in mongo_ledger_scope_and_debit
}


pub fn check_reservation_write(source: &DocumentSourceReservation, generations: bool)
    requires source.bytes <= 64,
{
    use DocumentChargeObservation::{Read, Skipped};
    let prior = reservation_write(false, Some(true), Skipped, [0, 0, 0], [1, 100, 100], source, generations);
    let fresh = reservation_write(false, None, Read(None), [0, 0, 0], [1, 100, 100], source, generations);
    let same_doc = reservation_write(false, None, Read(Some(true)), [1, 0, 1], [1, 100, 100], source, generations);
    let skipped = reservation_write(false, None, Skipped, [1, 0, 1], [1, 100, 100], source, generations);
    let deleted = reservation_write(true, Some(true), Skipped, [0, 0, 0], [1, 100, 100], source, generations);
    let mismatched = reservation_write(false, Some(false), Skipped, [0, 0, 0], [1, 100, 100], source, generations);
    let ghost first = match fresh {
        Ok(ReservationWrite::New { insert_document, open_slot, debit, reserve }) =>
            insert_document && open_slot == generations && debit@ == seq![1u64, source.bytes, 1u64]
                && reserve == (ReserveSource { already_charged: false, generations }),
        _ => false,
    };
    let ghost subsequent = match same_doc {
        Ok(ReservationWrite::New { insert_document, open_slot, debit, reserve }) =>
            !insert_document && !open_slot && debit@ == seq![0u64, source.bytes, 1u64]
                && reserve == (ReserveSource { already_charged: false, generations }),
        _ => false,
    };
    assert(first && subsequent && prior == Ok(ReservationWrite::Existing(ReserveSource { already_charged: true, generations })) && skipped == Err(DocumentError::Corrupt) && deleted == Err(DocumentError::NotFound) && mismatched == Err(DocumentError::Corrupt)); // checks reservation_write_result with mongo_quota_client::check_reservation_write in mongo_ledger_scope_and_debit
}

}

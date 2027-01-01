use cma_sandbox_ops::outbox_attempt_rules::*;
use cma_sandbox_ops::outbox_rules::AttemptError;
use vstd::prelude::*;

verus! {

pub fn check_holder_to_ask() {
    let other = holder_to_ask(Some("former"), "member");
    let own = holder_to_ask(Some("member"), "member");
    let unnamed = holder_to_ask(Some(""), "member");
    let free = holder_to_ask(None, "member");
    proof {
        reveal_strlit("former");
        reveal_strlit("member");
        reveal_strlit("");
        assert("former"@[0] != "member"@[0]);
    }
    assert(other is Some && other->0@ == "former"@ && own is None && unnamed is None && free is None); // checks holder_to_ask_rule with outbox_attempt_client::check_holder_to_ask in outbox_debt_claim::only_another_named_holder_is_asked
}

pub fn check_next_debt_revision() {
    let first = next_debt_revision(None);
    let next = next_debt_revision(Some(4));
    let last = next_debt_revision(Some(i64::MAX));
    assert(first == Some(1i64) && next == Some(5i64) && last is None); // checks next_debt_revision_rule with outbox_attempt_client::check_next_debt_revision in outbox_debt_claim::each_claim_counts_one_on
}

pub fn check_claim_refusal() {
    let found = claim_refusal(Some(AttemptError::CounterExhausted), Some(AttemptError::InvalidPayload));
    let claimed = claim_refusal(None, Some(AttemptError::InvalidPayload));
    let readable = claim_refusal(None, None);
    assert(found == Some(AttemptError::CounterExhausted) && claimed == Some(AttemptError::InvalidPayload) && readable is None); // checks claim_refusal_rule with outbox_attempt_client::check_claim_refusal in outbox_debt_claim::a_claim_keeps_the_first_refusal
}

pub fn check_discovered_invalid_metadata() {
    let missing = discovered_invalid_metadata(None);
    let envelope = discovered_invalid_metadata(Some(AttemptError::InvalidEnvelope));
    let payload = discovered_invalid_metadata(Some(AttemptError::InvalidPayload));
    assert(!missing && envelope && !payload); // checks discovered_invalid_metadata_rule with outbox_attempt_client::check_discovered_invalid_metadata in outbox_debt_claim::a_claim_asks_the_former_holder_before_it_writes
}

pub fn check_attempt_admission() {
    let invalid = Some(AttemptError::InvalidPayload);
    let readable = attempt_admission(None, None, Some(3));
    let refused = attempt_admission(invalid, None, None);
    let foreign = attempt_admission(invalid, Some(AttemptError::InvalidEnvelope), Some(3));
    let own = attempt_admission(invalid, invalid, Some(i64::MAX));
    let full = attempt_admission(None, None, Some(i64::MAX));
    assert(readable is Admitted && refused is RefusedDebt && foreign is RefusedDebt && own is Admitted && full is Exhausted); // checks attempt_admission_rule with outbox_attempt_client::check_attempt_admission in outbox_debt_claim::a_refused_or_exhausted_debt_ends_only_as_a_dead_letter
}

pub fn check_attempt_end() {
    let settled = attempt_end(AttemptReport::Settled, false, false, 1, 0, 10);
    let blocked = attempt_end(AttemptReport::Settled, true, false, 1, 0, 10);
    let home_only = attempt_end(AttemptReport::Settled, false, true, 1, 0, 10);
    let both = attempt_end(AttemptReport::Settled, true, true, 1, 0, 10);
    let home = attempt_end(AttemptReport::HomeSettled, true, true, 1, 0, 10);
    let held = attempt_end(AttemptReport::Held { error: AttemptError::ReauthorizationRequired }, false, false, 1, 0, 10);
    let other = attempt_end(AttemptReport::Held { error: AttemptError::Unavailable }, false, false, 1, 0, 10);
    let later = attempt_end(AttemptReport::Repeated { next_at_ms: 11 }, false, false, 1, 0, 10);
    let now = attempt_end(AttemptReport::Repeated { next_at_ms: 10 }, false, false, 1, 0, 10);
    let revisions = attempt_end(AttemptReport::Repeated { next_at_ms: 10 }, false, false, i64::MAX, 0, 10);
    let attempts = attempt_end(AttemptReport::Repeated { next_at_ms: 11 }, false, false, 1, i64::MAX - 1, 10);
    let closed = attempt_end(AttemptReport::DeadLetter, true, false, i64::MAX, i64::MAX, 10);
    let again = attempt_end(AttemptReport::Readmitted, true, false, i64::MAX, i64::MAX, 10);
    assert(settled is Settled && blocked is NeedsEvidence && home_only is NeedsEvidence && both is NeedsEvidence && home is Settled && held is Pending && other is HoldReason && later is Pending && now is RetryTime && revisions is Exhausted && attempts is Exhausted && closed is DeadLetter && again is Pending); // checks attempt_end_rule with outbox_attempt_client::check_attempt_end in outbox_debt_claim::each_report_ends_the_attempt_in_its_own_way
}

pub fn check_attempt_step() {
    let counted = attempt_step(i64::MAX - 1);
    let full = attempt_step(i64::MAX);
    assert(counted == 1 && full == 0); // checks attempt_step_rule with outbox_attempt_client::check_attempt_step in outbox_debt_claim::the_count_of_attempts_stops_at_its_last_number
}

}

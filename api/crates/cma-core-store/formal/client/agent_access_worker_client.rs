use cma_core_store::agent_access_requests::{worker_rules::*, AgentAccessPhase};
use vstd::prelude::*;

verus! {

pub fn check_worker_transition() {
    use AgentAccessPhase::*;
    let quiet = legal_transition(Connecting, WaitingQuiet);
    let notify = legal_transition(Notifying, Notifying);
    let success = legal_transition(Notifying, Succeeded);
    let early = legal_transition(Connecting, Succeeded);
    let backwards = legal_transition(Granting, Pausing);
    assert(quiet && notify && success && !early && !backwards); // checks worker_transition with agent_access_worker_client::check_worker_transition in agent_access_worker::worker_rules_preserve_custody_and_refusal_boundaries
}

pub fn check_claim_revision() {
    let next = next_claim_revision(12);
    let overflow = next_claim_revision(u64::MAX);
    assert(next == Some(13) && overflow.is_none()); // checks claim_revision_is_next with agent_access_worker_client::check_claim_revision in agent_access_worker::worker_rules_preserve_custody_and_refusal_boundaries
}

pub fn check_worker_replacement() {
    let stale = exactly_one_match(0);
    let owned = exactly_one_match(1);
    let ambiguous = exactly_one_match(2);
    assert(!stale && owned && !ambiguous); // checks one_replacement_matches with agent_access_worker_client::check_worker_replacement in agent_access_worker::worker_rules_preserve_custody_and_refusal_boundaries
}

pub fn check_worker_holder() {
    let full = holder_is_valid(128, false);
    let long = holder_is_valid(129, false);
    let blank = holder_is_valid(3, true);
    assert(full && !long && !blank); // checks worker_holder_fits with agent_access_worker_client::check_worker_holder in agent_access_worker::worker_rules_preserve_custody_and_refusal_boundaries
}

pub fn check_worker_retry_delay() {
    let immediate = retry_delay_millis(0);
    let last = retry_delay_millis(86_400_000);
    let too_late = retry_delay_millis(86_400_001);
    assert(immediate == Some(0) && last == Some(86_400_000) && too_late.is_none()); // checks access_retry_millis_match with agent_access_worker_client::check_worker_retry_delay in agent_access_worker::worker_rules_preserve_custody_and_refusal_boundaries
}

pub fn check_worker_failure_code() {
    let expected = [b'a', b'_', b'z'];
    let malformed = [b'a', b'-'];
    let accepted = failure_code_is_valid(&expected);
    let bad = failure_code_is_valid(&malformed);
    let empty = failure_code_is_valid(&[]);
    assert(accepted && !bad && !empty); // checks worker_failure_code with agent_access_worker_client::check_worker_failure_code in agent_access_worker::worker_rules_preserve_custody_and_refusal_boundaries
}

}

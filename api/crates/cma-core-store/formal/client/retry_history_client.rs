use cma_core_store::agent_control_retry::history::rules::*;
use cma_core_store::agent_log_storage::legacy_proof::rules::ProofResult;
use vstd::prelude::*;

verus! {

fn a_kept_summary_answers_only_with_the_observed_end() {
    let proved = kept_step(ProofResult::Proved, true);
    let moved = kept_step(ProofResult::Proved, false);
    let unproved = kept_step(ProofResult::Unproved, true);
    let damaged = kept_step(ProofResult::Corrupt, true);
    let refused = kept_step(ProofResult::Refused, false);
    assert(proved is Answer && moved is Moved && unproved is Scan && damaged is Scan && refused is Answer); // checks retry_kept_step_rule with retry_history_client::a_kept_summary_answers_only_with_the_observed_end in retry_history::a_kept_summary_answers_only_with_the_observed_end
}

fn a_scan_is_counted_for_its_reason() {
    let capacity = scan_reason(true, 7u64, 8u64);
    let publication = scan_reason(false, 7u64, 8u64);
    assert(capacity == 7 && publication == 8); // checks retry_scan_reason_rule with retry_history_client::a_scan_is_counted_for_its_reason in retry_history::a_scan_is_counted_for_its_reason
}

fn only_a_checked_scan_with_the_observed_end_proves() {
    let proved = history_end(true, Some((7u64, true)));
    let invalid = history_end(true, Some((7u64, false)));
    let moved = history_end(false, Some((7u64, true)));
    let unchecked = history_end(true, None::<(u64, bool)>);
    assert(proved == HistoryEnd::Proved(7u64) && invalid is Invalid && moved is Moved && unchecked is Moved); // checks retry_history_end_rule with retry_history_client::only_a_checked_scan_with_the_observed_end_proves in retry_history::only_a_checked_scan_with_the_observed_end_proves
}

} // verus!

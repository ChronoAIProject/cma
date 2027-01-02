use cma_core_store::agent_admission_errors::rules::AdmissionError;
use cma_core_store::agent_capacity_recovery::observations::rules::{Outcome, Stage};
use cma_core_store::agent_worker_transaction::pending_adoption::staging::rules::*;
use cma_kit_mongo::transactions::CommitResolution;
use vstd::prelude::*;

verus! {

fn a_witness_needs_an_open_work_lease<'a>(expires: &'a str, now: &'a str) {
    let open = work_lease_open(Some(expires), now, |_expires: &'a str, _now: &'a str| -> (later: bool) ensures later { true });
    let ended = work_lease_open(Some(expires), now, |_expires: &'a str, _now: &'a str| -> (later: bool) ensures !later { false });
    let none = work_lease_open(None, now, |_expires: &'a str, _now: &'a str| -> (later: bool) ensures later { true });
    assert(open && !ended && !none); // checks adoption_work_lease_rule with adoption_staging_client::a_witness_needs_an_open_work_lease in adoption_staging::a_witness_needs_an_open_work_lease
}

fn only_an_unchanged_witness_goes_on() {
    let reused = admission_step(true, false, false);
    let admitted = admission_step(false, true, true);
    let off = admission_step(false, true, false);
    let changed = admission_step(false, false, true);
    assert(reused is Reuse && admitted is Admit && off is Refuse && changed is Refuse); // checks adoption_admission_rule with adoption_staging_client::only_an_unchanged_witness_goes_on in adoption_staging::only_an_unchanged_witness_goes_on
}

fn a_closed_gate_refuses_a_replacement() {
    let first = gate_step(true, false);
    let next = gate_step(true, true);
    let skipped = gate_step(false, false);
    let refused = gate_step(false, true);
    assert(first is Admit && next is Admit && skipped is Skip && refused is Refuse); // checks adoption_gate_rule with adoption_staging_client::a_closed_gate_refuses_a_replacement in adoption_staging::a_closed_gate_refuses_a_replacement
}

fn a_witness_is_replaced_as_it_was_read() {
    let nothing = replaced_witness::<u64>(None, true);
    let replaced = replaced_witness(Some(3u64), true);
    let refused = replaced_witness(Some(3u64), false);
    assert(nothing is Nothing && replaced == Replaced::Witness(3u64) && refused is Refused); // checks adoption_marker_rule with adoption_staging_client::a_witness_is_replaced_as_it_was_read in adoption_staging::a_witness_is_replaced_as_it_was_read
}

fn only_a_known_commit_is_staged() {
    let first = admission_end::<u64>(CommitResolution::Committed, true);
    let again = admission_end::<u64>(CommitResolution::Committed, false);
    let unknown = admission_end(CommitResolution::Unknown(7u64), true);
    let retry = admission_end(CommitResolution::Retry(7u64), true);
    let failed = admission_end(CommitResolution::Failed(7u64), true);
    assert(first.admitted && first.count == Some((Stage::Admitted, Outcome::Committed)) && again.admitted && again.count == Some((Stage::Admitted, Outcome::Replay)) && !unknown.admitted && unknown.count == Some((Stage::Blocked, Outcome::Unknown)) && !retry.admitted && retry.count == Some((Stage::Blocked, Outcome::KnownAbort)) && !failed.admitted && failed.count is None); // checks adoption_admission_end_rule with adoption_staging_client::only_a_known_commit_is_staged in adoption_staging::only_a_known_commit_is_staged
}

fn every_error_has_its_answer() {
    let domain = staging_error::<u64, u8>(AdmissionError::Domain(3), 4, 5);
    let duplicate = staging_error::<u64, u8>(AdmissionError::AgentDuplicate, 4, 5);
    let driver = staging_error::<u64, u8>(AdmissionError::Driver(9), 4, 5);
    assert(domain == 3 && duplicate == 4 && driver == 5); // checks adoption_error_rule with adoption_staging_client::every_error_has_its_answer in adoption_staging::every_error_has_its_answer
}

/// The same inputs have one answer.
proof fn work_lease_open_has_one_answer<'a, F: Fn(&'a str, &'a str) -> bool>(
    expires: Option<&'a str>, now: &'a str, later: F, one: bool, other: bool,
)
    requires
        forall |expires: &'a str, now: &'a str| later.requires((expires, now)),
        forall |expires: &'a str, now: &'a str, yes: bool| !(#[trigger] later.ensures((expires, now), yes) && later.ensures((expires, now), !yes)),
        adoption_work_lease_rule(expires, now, later, one),
        adoption_work_lease_rule(expires, now, later, other),
    ensures
        one == other,
{
}

}

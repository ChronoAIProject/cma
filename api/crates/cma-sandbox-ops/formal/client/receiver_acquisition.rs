use cma_operation_runner::fenced_timeout::Confirmed;
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_ops::worker::receiver_acquisition_rules::{
    receiver_candidate_parent, receiver_operation_admitted, reclaimed_receiver,
};
use vstd::prelude::*;

verus! {
pub fn check_receiver_candidate_parent_rule(candidate: &str, parent: &str) {
    let actual = receiver_candidate_parent(candidate, parent);
    let exact = receiver_candidate_parent("a", "a");
    let foreign = receiver_candidate_parent("a", "b");
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    assert(exact && !foreign); // checks receiver_candidate_parent_rule with receiver_acquisition::check_receiver_candidate_parent_rule in receiver_placement::receiver_acquisition_checks_the_parent_and_durable_operation
    assert(actual == (candidate@ == parent@));
}

pub fn check_receiver_operation_admitted_rule(expected: Option<&str>, durable: &str, kind: MajorOpKind) {
    let actual = receiver_operation_admitted(expected, durable, kind);
    let exact = receiver_operation_admitted(Some("a"), "a", MajorOpKind::ReviveSandbox);
    let foreign = receiver_operation_admitted(Some("b"), "a", MajorOpKind::ReviveSandbox);
    let discovered = receiver_operation_admitted(None, "a", MajorOpKind::PauseSandbox);
    let retirement = receiver_operation_admitted(None, "a", MajorOpKind::RetireSandbox);
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    assert(exact && !foreign && discovered && !retirement); // checks receiver_operation_admitted_rule with receiver_acquisition::check_receiver_operation_admitted_rule in receiver_placement::receiver_acquisition_checks_the_parent_and_durable_operation
    assert(actual == (match expected { Some(pinned) => pinned@ == durable@, None => true }
        && !(kind is RetireSandbox)));
}

pub fn check_reclaimed_receiver_rule(confirmation: Confirmed<u64>) {
    let actual = reclaimed_receiver(confirmation);
    let applied = reclaimed_receiver(Confirmed::Applied(17u64));
    let replayed = reclaimed_receiver(Confirmed::Replayed(23u64));
    let stale = reclaimed_receiver::<u64>(Confirmed::StaleFence);
    let superseded = reclaimed_receiver::<u64>(Confirmed::Superseded);
    assert(applied == Some(17u64) && replayed == Some(23u64) && stale is None && superseded is None); // checks reclaimed_receiver_rule with receiver_acquisition::check_reclaimed_receiver_rule in receiver_placement::receiver_reclaim_reads_and_writes_only_the_selected_route
    assert(match confirmation {
        Confirmed::Applied(written) | Confirmed::Replayed(written) => actual == Some(written),
        Confirmed::StaleFence | Confirmed::Superseded => actual is None,
    });
}
}

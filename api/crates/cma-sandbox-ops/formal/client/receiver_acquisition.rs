use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_ops::worker::receiver_acquisition_rules::{
    receiver_candidate_parent, receiver_operation_admitted,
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
}

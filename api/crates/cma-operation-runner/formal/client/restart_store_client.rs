use cma_operation_runner::fenced_timeout::restart_store_rules::{
    restart_pin_entry, restart_pin_provenance, restart_pin_runtime,
    RestartPinProvenance, RestartPinRuntime,
};
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use vstd::prelude::*;

verus! {

pub fn check_pin_entry(
    kind: MajorOpKind, phase: OpExecPhase, writer: u64, requested: u64,
    agent: &str, slot: &str, attachment: &str, held: u8,
) {
    let pinned = restart_pin_entry(kind, phase, writer, requested, agent, slot, attachment, Some(&held));
    let absent = restart_pin_entry::<u8>(kind, phase, writer, requested, agent, slot, attachment, None);
    let ghost expected = if kind is RestartAgent && phase is Executing && writer == requested
        && agent@ == slot@ && attachment@ == slot@
    {
        Some(&held)
    } else {
        None
    };
    assert(pinned == expected && absent is None); // checks restart_pin_entry_rule with restart_store_client::check_pin_entry in restart_store::only_the_original_executing_request_admits_a_pin
}

pub fn check_pin_runtime(left: RestartPinRuntime<'_>, right: RestartPinRuntime<'_>) {
    let same = restart_pin_runtime(left, right);
    let ghost changed = left.boot@ != right.boot@ || left.home@ != right.home@
        || left.sandbox@ != right.sandbox@ || left.generation != right.generation;
    assert(same == !changed); // checks restart_pin_runtime_rule with restart_store_client::check_pin_runtime in restart_store::runtime_and_provenance_compare_every_original_coordinate
}

pub fn check_pin_provenance(left: RestartPinProvenance<'_>, right: RestartPinProvenance<'_>) {
    let same = restart_pin_provenance(left, right);
    let ghost workspace = match (left.workspace, right.workspace) {
        (Some(left), Some(right)) => left@ == right@,
        (None, None) => true,
        _ => false,
    };
    let ghost runtime = left.runtime.boot@ == right.runtime.boot@
        && left.runtime.home@ == right.runtime.home@
        && left.runtime.sandbox@ == right.runtime.sandbox@
        && left.runtime.generation == right.runtime.generation;
    assert(same == (left.originating_fence == right.originating_fence && runtime && workspace)); // checks restart_pin_provenance_rule with restart_store_client::check_pin_provenance in restart_store::runtime_and_provenance_compare_every_original_coordinate
}

}

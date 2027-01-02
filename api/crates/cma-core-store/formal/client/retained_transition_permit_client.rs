use cma_core_store::retained_provider_readback::transition_permit_rules::stored_permit_use_rule;
use cma_core_store::retained_provider_readback::transition_permit_rules::StoredPermitUse;
use cma_core_store::retained_provider_readback::rules::{retained_comparison_single_answer, PermitAction};
use cma_core_store::retained_provider_readback::transition_permit_rules::{
    dispatch_open, permit_route_is, qualified_permit_route, retained_permit_request, retained_permit_route,
    stored_permit_use, PermitGeneration, PermitPurpose, PermitRuntime,
};
use cma_operation_runner::fenced_timeout::OperationResource;
use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus, OpExecPhase};
use vstd::prelude::*;

verus! {
    pub fn each_retained_operation_has_its_own_permit() {
        let pause = retained_permit_route(PermitPurpose::Forward, MajorOpKind::PauseSandbox, OpExecPhase::Executing, 8, 9);
        let revive = retained_permit_route(PermitPurpose::Forward, MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback, 8, 9);
        let rollback = retained_permit_route(PermitPurpose::ReviveRollback, MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback, 9, 9);
        let old = retained_permit_route(PermitPurpose::ReviveRollback, MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback, 8, 9);
        let early = retained_permit_route(PermitPurpose::ReviveRollback, MajorOpKind::ReviveSandbox, OpExecPhase::Executing, 9, 9);
        let paused = retained_permit_route(PermitPurpose::ReviveRollback, MajorOpKind::PauseSandbox, OpExecPhase::FencingRollback, 9, 9);
        let update = retained_permit_route(PermitPurpose::Forward, MajorOpKind::UpdateSandboxImage, OpExecPhase::Executing, 9, 9);
        let wrong_successor = retained_permit_route(PermitPurpose::ReviveRollback, MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback, 10, 9);
        let ghost forward = "op_runtime_transition_permit"@;
        let ghost routed = pause is Some && revive is Some && rollback is Some
            && permit_route_is(pause->0, SandboxStatus::Pausing, PermitRuntime::Current, PermitAction::Suspend, "pause.suspend"@, forward, PermitGeneration::Source)
            && permit_route_is(revive->0, SandboxStatus::Reviving, PermitRuntime::Suspended, PermitAction::Resume, "revive.resume"@, forward, PermitGeneration::Source)
            && permit_route_is(rollback->0, SandboxStatus::Reviving, PermitRuntime::Suspended, PermitAction::Suspend, "revive.rollback_suspend"@, "op_revive_rollback_suspend_permit"@, PermitGeneration::Operation);
        assert(routed && old is None && early is None && paused is None && update is None && wrong_successor is None); // checks retained_permit_route_rule with retained_transition_permit_client::each_retained_operation_has_its_own_permit in retained_revive_readback::each_retained_operation_has_its_own_permit
    }

    pub fn a_fenced_operation_cannot_propose_its_forward_permit() {
        let resource = OperationResource::Sandbox;
        proof { reveal_strlit("sandbox-a"); reveal_strlit("sandbox-b"); }
        let proposes = retained_permit_request(&resource, "sandbox-a", "sandbox-a", PermitPurpose::Forward, Some(&9u64), OpExecPhase::Executing);
        let fenced = retained_permit_request(&resource, "sandbox-a", "sandbox-a", PermitPurpose::Forward, Some(&9u64), OpExecPhase::FencingRollback);
        let reads = retained_permit_request::<u64>(&resource, "sandbox-a", "sandbox-a", PermitPurpose::Forward, None, OpExecPhase::FencingRollback);
        let rollback = retained_permit_request(&resource, "sandbox-a", "sandbox-a", PermitPurpose::ReviveRollback, Some(&9u64), OpExecPhase::FencingRollback);
        let early_rollback_request = retained_permit_request(&resource, "sandbox-a", "sandbox-a", PermitPurpose::ReviveRollback, Some(&9u64), OpExecPhase::Executing);
        let child = retained_permit_request::<u64>(&OperationResource::Agent("agent-a".to_owned()), "sandbox-a", "sandbox-a", PermitPurpose::Forward, None, OpExecPhase::Executing);
        let foreign = retained_permit_request::<u64>(&resource, "sandbox-a", "sandbox-b", PermitPurpose::Forward, None, OpExecPhase::Executing);
        let original = retained_permit_request::<u64>(&resource, "sandbox-a", "sandbox-a", PermitPurpose::Forward, None, OpExecPhase::Executing);
        assert(proposes && !fenced && reads && rollback && early_rollback_request && !child && !foreign && original); // checks retained_permit_request_rule with retained_transition_permit_client::a_fenced_operation_cannot_propose_its_forward_permit in retained_revive_readback::a_fenced_operation_cannot_propose_its_forward_permit
    }

    pub fn a_permit_needs_both_route_and_request() {
        let resource = OperationResource::Sandbox;
        proof { reveal_strlit("sandbox-a"); reveal_strlit("sandbox-b"); }
        let read = qualified_permit_route::<u64>(&resource, "sandbox-a", "sandbox-a",
            PermitPurpose::Forward, None, MajorOpKind::PauseSandbox, OpExecPhase::FencingRollback, (7, 7));
        let proposed = qualified_permit_route(&resource, "sandbox-a", "sandbox-a",
            PermitPurpose::Forward, Some(&7u64), MajorOpKind::PauseSandbox, OpExecPhase::FencingRollback, (7, 7));
        let foreign = qualified_permit_route::<u64>(&resource, "sandbox-a", "sandbox-b",
            PermitPurpose::Forward, None, MajorOpKind::PauseSandbox, OpExecPhase::Executing, (7, 7));
        let stale = qualified_permit_route(&resource, "sandbox-a", "sandbox-a",
            PermitPurpose::ReviveRollback, Some(&7u64), MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback, (7, 8));
        let current = qualified_permit_route(&resource, "sandbox-a", "sandbox-a",
            PermitPurpose::ReviveRollback, Some(&8u64), MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback, (8, 8));
        assert(read is Some && read->0.effect@ == "pause.suspend"@ && proposed is None && foreign is None && stale is None && current is Some && current->0.field@ == "op_revive_rollback_suspend_permit"@); // checks qualified_permit_route_rule with retained_transition_permit_client::a_permit_needs_both_route_and_request in retained_revive_readback::a_permit_requires_both_the_route_and_request
    }

    pub fn only_an_executing_operation_can_still_dispatch() {
        let executing = dispatch_open(OpExecPhase::Executing);
        let fenced = dispatch_open(OpExecPhase::FencingRollback);
        assert(executing && !fenced); // checks dispatch_open_rule with retained_transition_permit_client::only_an_executing_operation_can_still_dispatch in retained_revive_readback::only_an_executing_operation_can_still_dispatch
    }

    pub fn a_stored_forward_permit_never_changes(current: u64, proposed: u64) {
        let compared = stored_permit_use(PermitPurpose::ReviveRollback, Some(current), Some(proposed),
            |current: u64, next: u64| -> (same: bool) ensures same == (current == next), { current == next });
        let first = stored_permit_use(PermitPurpose::Forward, None, Some(7u64),
            |current: u64, next: u64| -> (same: bool) ensures same == (current == next), { current == next });
        let none = stored_permit_use(PermitPurpose::Forward, None::<u64>, None,
            |current: u64, next: u64| -> (same: bool) ensures same == (current == next), { current == next });
        let forward = stored_permit_use(PermitPurpose::Forward, Some(7u64), Some(8u64),
            |current: u64, next: u64| -> (same: bool) requires false, { true });
        let same = stored_permit_use(PermitPurpose::ReviveRollback, Some(7u64), Some(7u64),
            |current: u64, next: u64| -> (same: bool) ensures same == (current == next), { current == next });
        let read = stored_permit_use(PermitPurpose::ReviveRollback, Some(7u64), None,
            |current: u64, next: u64| -> (same: bool) requires false, { true });
        let newer = stored_permit_use(PermitPurpose::ReviveRollback, Some(7u64), Some(8u64),
            |current: u64, next: u64| -> (same: bool) ensures same == (current == next), { current == next });
        assert((compared is Replay) == (current == proposed) && (compared is Replace) == (current != proposed) && first is Reserve && none is Replay && forward is Replay && same is Replay && read is Replay && newer is Replace); // checks stored_permit_use_rule with retained_transition_permit_client::a_stored_forward_permit_never_changes in retained_revive_readback::a_stored_forward_permit_never_changes
    }

/// The same inputs have one answer.
proof fn stored_permit_use_has_one_answer<T, F: FnOnce(T, T) -> bool>(
    purpose: PermitPurpose, stored: Option<T>, proposed: Option<T>, same: F, one: StoredPermitUse, other: StoredPermitUse,
)
    requires
        (stored, proposed) matches (Some(current), Some(next))
        ==> (purpose is ReviveRollback ==> (same.requires((current, next))
            && retained_comparison_single_answer(same, (current, next)))),
        stored_permit_use_rule(purpose, stored, proposed, same, one),
        stored_permit_use_rule(purpose, stored, proposed, same, other),
    ensures
        one == other,
{
}
}

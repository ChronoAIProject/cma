use cma_core_store::retained_provider_readback::transition_permit_rules::{
    dispatch_open, permit_route_is, retained_permit_request, retained_permit_route,
    stored_permit_use, PermitGeneration, PermitPurpose, PermitRuntime,
};
use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus, OpExecPhase};
use vstd::prelude::*;

verus! {
    pub fn each_retained_operation_has_its_own_permit() {
        let pause = retained_permit_route(PermitPurpose::Forward, MajorOpKind::PauseSandbox, OpExecPhase::Executing, false);
        let revive = retained_permit_route(PermitPurpose::Forward, MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback, false);
        let rollback = retained_permit_route(PermitPurpose::ReviveRollback, MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback, true);
        let old = retained_permit_route(PermitPurpose::ReviveRollback, MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback, false);
        let early = retained_permit_route(PermitPurpose::ReviveRollback, MajorOpKind::ReviveSandbox, OpExecPhase::Executing, true);
        let paused = retained_permit_route(PermitPurpose::ReviveRollback, MajorOpKind::PauseSandbox, OpExecPhase::FencingRollback, true);
        let update = retained_permit_route(PermitPurpose::Forward, MajorOpKind::UpdateSandboxImage, OpExecPhase::Executing, true);
        let ghost forward = "op_runtime_transition_permit"@;
        let ghost routed = pause is Some && revive is Some && rollback is Some
            && permit_route_is(pause->0, SandboxStatus::Pausing, PermitRuntime::Current, true, "pause.suspend"@, forward, PermitGeneration::Source)
            && permit_route_is(revive->0, SandboxStatus::Reviving, PermitRuntime::Suspended, false, "revive.resume"@, forward, PermitGeneration::Source)
            && permit_route_is(rollback->0, SandboxStatus::Reviving, PermitRuntime::Suspended, true, "revive.rollback_suspend"@, "op_revive_rollback_suspend_permit"@, PermitGeneration::Operation);
        assert(routed && old is None && early is None && paused is None && update is None); // checks retained_permit_route_rule with retained_transition_permit_client::each_retained_operation_has_its_own_permit in retained_transition_permit::each_retained_operation_has_its_own_permit
    }

    pub fn a_fenced_operation_cannot_propose_its_forward_permit() {
        let proposes = retained_permit_request(true, true, PermitPurpose::Forward, true, OpExecPhase::Executing);
        let fenced = retained_permit_request(true, true, PermitPurpose::Forward, true, OpExecPhase::FencingRollback);
        let reads = retained_permit_request(true, true, PermitPurpose::Forward, false, OpExecPhase::FencingRollback);
        let rollback = retained_permit_request(true, true, PermitPurpose::ReviveRollback, true, OpExecPhase::FencingRollback);
        let child = retained_permit_request(false, true, PermitPurpose::Forward, false, OpExecPhase::Executing);
        let foreign = retained_permit_request(true, false, PermitPurpose::Forward, false, OpExecPhase::Executing);
        assert(proposes && !fenced && reads && rollback && !child && !foreign); // checks retained_permit_request_rule with retained_transition_permit_client::a_fenced_operation_cannot_propose_its_forward_permit in retained_transition_permit::a_fenced_operation_cannot_propose_its_forward_permit
    }

    pub fn only_an_executing_operation_can_still_dispatch() {
        let executing = dispatch_open(OpExecPhase::Executing);
        let fenced = dispatch_open(OpExecPhase::FencingRollback);
        assert(executing && !fenced); // checks dispatch_open_rule with retained_transition_permit_client::only_an_executing_operation_can_still_dispatch in retained_transition_permit::only_an_executing_operation_can_still_dispatch
    }

    pub fn a_stored_forward_permit_never_changes() {
        let first = stored_permit_use(PermitPurpose::Forward, false, Some(false));
        let none = stored_permit_use(PermitPurpose::Forward, false, None);
        let forward = stored_permit_use(PermitPurpose::Forward, true, Some(false));
        let same = stored_permit_use(PermitPurpose::ReviveRollback, true, Some(true));
        let read = stored_permit_use(PermitPurpose::ReviveRollback, true, None);
        let newer = stored_permit_use(PermitPurpose::ReviveRollback, true, Some(false));
        assert(first is Reserve && none is Replay && forward is Replay && same is Replay && read is Replay && newer is Replace); // checks stored_permit_use_rule with retained_transition_permit_client::a_stored_forward_permit_never_changes in retained_transition_permit::a_stored_forward_permit_never_changes
    }
}

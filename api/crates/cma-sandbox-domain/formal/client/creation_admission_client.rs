use cma_sandbox_domain::creation_admission_rules::{
    creation_admission_allowed, creation_restore_participant, plan_creation_admission, CreationAdmissionPlan,
};
use cma_sandbox_domain::lease::ActiveOpLease;
use cma_sandbox_domain::revive::SandboxReviveCause;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};
use vstd::prelude::*;

verus! {

pub fn check_creation_admission_status(status: SandboxStatus, capture: bool, lease: Option<&ActiveOpLease>) {
    let allowed = creation_admission_allowed(status, capture, lease);
    assert(capture ==> !allowed); // checks creation_admission_status_rule with creation_admission_client::check_creation_admission_status in creation_admission::capture_and_retained_lease_gate_child_creation
    assert(status is Reviving && lease is None ==> !allowed);
    let active = creation_admission_allowed(SandboxStatus::Active, false, None);
    let held = creation_admission_allowed(SandboxStatus::Active, true, None);
    let retired = creation_admission_allowed(SandboxStatus::Retired, false, None);
    assert(active && !held && !retired);
}

pub fn check_creation_admission_plan(revision: u64, lease: ActiveOpLease) {
    let active = plan_creation_admission(SandboxStatus::Active, false, None, SandboxReviveCause::AgentCreation, None, revision);
    let ghost advances = match active {
        Ok(CreationAdmissionPlan::Refresh { revision: next }) => next as int == revision as int + 1,
        _ => false,
    };
    assert(revision < u64::MAX ==> advances); // checks creation_admission_plan_rule with creation_admission_client::check_creation_admission_plan in creation_admission::child_plan_keeps_exact_lease_and_refuses_revision_overflow
    assert(revision == u64::MAX ==> active is Err);
    let ghost original = lease;
    let paused = plan_creation_admission(SandboxStatus::Paused, false, None, SandboxReviveCause::TriggerLaunch, Some(lease), 4);
    assert(match paused {
        Ok(CreationAdmissionPlan::Revive(retained)) => retained == original,
        _ => false,
    });
    let wrong_cause = plan_creation_admission(SandboxStatus::Active, false, None, SandboxReviveCause::AgentMessage, None, 2);
    let refresh = plan_creation_admission(SandboxStatus::Active, false, None, SandboxReviveCause::WorkspaceCreation, None, 2);
    assert(wrong_cause is Err && refresh == Ok(CreationAdmissionPlan::Refresh { revision: 3 }));
}

pub fn check_creation_restore_participant(home: bool, status: AgentStatus, stop: bool) {
    let restore = creation_restore_participant(home, status, stop);
    assert(restore ==> !(status is Starting) && !stop && home); // checks creation_restore_participant_rule with creation_admission_client::check_creation_restore_participant in creation_admission::restoration_excludes_starting_and_stopping_agents
    let ready = creation_restore_participant(true, AgentStatus::Ready, false);
    let starting = creation_restore_participant(true, AgentStatus::Starting, false);
    let stopped = creation_restore_participant(true, AgentStatus::Ready, true);
    assert(ready && !starting && !stopped);
}

} // verus!

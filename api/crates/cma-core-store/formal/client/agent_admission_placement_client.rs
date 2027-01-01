use cma_core_store::agent_admission::placement::rules::*;
use cma_core_store::workspace_admission::rules::AdmissionKind;
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus};
use vstd::prelude::*;

verus! {

pub fn a_new_agent_needs_a_workspace_of_its_owner(foreign: &str, owner: &str)
    requires foreign@ != owner@,
{
    let own = workspace_is_owned(Some(owner), owner);
    let other = workspace_is_owned(Some(foreign), owner);
    let missing = workspace_is_owned(None, owner);
    assert(own && !other && !missing); // checks child_workspace_owner_rule with agent_admission_placement_client::a_new_agent_needs_a_workspace_of_its_owner in agent_admission_placement::a_new_agent_needs_parents_of_its_owner_that_take_it
}

pub fn a_new_agent_needs_parents_that_take_it(foreign: &str, owner: &str)
    requires foreign@ != owner@,
{
    let ready = ParentState { owner, workspace: WorkspaceStatus::Ready, bootstrap: false, accepts: true };
    let taken = parent_refusal(Some(ready), owner);
    let first = parent_refusal(Some(ParentState { workspace: WorkspaceStatus::Preparing, bootstrap: true, accepts: false, ..ready }), owner);
    let missing = parent_refusal(None, owner);
    let other = parent_refusal(Some(ParentState { owner: foreign, bootstrap: true, ..ready }), owner);
    let unready = parent_refusal(Some(ParentState { workspace: WorkspaceStatus::Preparing, accepts: false, ..ready }), owner);
    let closed = parent_refusal(Some(ParentState { accepts: false, ..ready }), owner);
    let workspace = Some(ParentRefusal::Workspace);
    let sandbox = Some(ParentRefusal::Sandbox);
    assert(taken is None && first is None && missing == sandbox && other == workspace && unready == workspace && closed == sandbox); // checks child_parent_refusal_rule with agent_admission_placement_client::a_new_agent_needs_parents_that_take_it in agent_admission_placement::a_new_agent_needs_parents_of_its_owner_that_take_it
}

pub fn a_profile_agent_needs_a_running_sandbox() {
    let running = profile_parent_ready(AdmissionKind::Profile, SandboxStatus::Active);
    let paused = profile_parent_ready(AdmissionKind::Profile, SandboxStatus::Paused);
    let manual = profile_parent_ready(AdmissionKind::Manual, SandboxStatus::Paused);
    assert(running && !paused && manual); // checks child_profile_parent_rule with agent_admission_placement_client::a_profile_agent_needs_a_running_sandbox in agent_admission_placement::every_origin_names_its_cause_and_its_parent
}

pub fn only_a_trigger_is_its_own_cause() {
    let trigger = creation_cause(AdmissionKind::Trigger, 1u8, 2u8);
    let manual = creation_cause(AdmissionKind::Manual, 1u8, 2u8);
    let profile = creation_cause(AdmissionKind::Profile, 1u8, 2u8);
    let lifecycle = creation_cause(AdmissionKind::Lifecycle, 1u8, 2u8);
    assert(trigger == 1 && manual == 2 && profile == 2 && lifecycle == 2); // checks child_cause_rule with agent_admission_placement_client::only_a_trigger_is_its_own_cause in agent_admission_placement::every_origin_names_its_cause_and_its_parent
}

pub fn a_recorded_launch_needs_its_own_initiation(own: &u8, other: &u8)
    requires *own != *other,
{
    let equal = |left: &u8, right: &u8| -> (same: bool) ensures same == (*left == *right) { *left == *right };
    let same = recorded_initiation(true, Some(own), Some(own), equal);
    let changed = recorded_initiation(true, Some(own), Some(other), equal);
    let absent = recorded_initiation(true, None, None, equal);
    let unrecorded = recorded_initiation(false, Some(own), Some(other), equal);
    assert(same == Ok::<Option<&u8>, OtherInitiation>(Some(own)) && changed is Err && absent is Err && unrecorded == Ok::<Option<&u8>, OtherInitiation>(None)); // checks child_initiation_rule with agent_admission_placement_client::a_recorded_launch_needs_its_own_initiation in agent_admission_placement::a_recorded_launch_needs_its_own_initiation
}

}

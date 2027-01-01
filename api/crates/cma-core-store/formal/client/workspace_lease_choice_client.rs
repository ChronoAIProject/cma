use cma_core_store::workspace_worker_store::scoped_evidence::lease_choice::{
    creation_id, creation_read, creation_result, plan_scoped_removal, removal_result,
    removal_suffix, scoped_removal_identity, scoped_removal_inputs, CreationRead,
};
use cma_operation_runner::{claim::Probe, writer::{ClaimRequest, LeasePlan, ObservedCustody}};
use cma_runtime_wire::agent_process_identity::unsigned_decimal_representation;
use cma_sandbox_domain::{
    lease::{lease_facts, ActiveOpLease, RemovalIdentity},
    status::WorkspaceStatus,
};
use vstd::prelude::*;

verus! {

pub fn probe_and_actual_presence_choose_the_read() {
    let start = creation_read(Probe::Start, None::<u64>);
    let decode = creation_read(Probe::Decode, Some(7u64));
    let missing = creation_read(Probe::Decode, None::<u64>);
    let retained = creation_read(Probe::Start, Some(7u64));
    let denied = creation_read(Probe::Decline, Some(7u64));
    let ghost exact = start is Start && (decode matches CreationRead::Decode(value) && value == 7)
        && missing is Decline && retained is Decline && denied is Decline;
    assert(exact); // checks workspace_creation_read with workspace_lease_choice_client::probe_and_actual_presence_choose_the_read in workspace_scoped_evidence::creation_route_refuses_mismatched_observation
}

pub fn creation_id_uses_the_exact_workspace(id: &str) {
    let plan = creation_id(id);
    assert(plan.prefix@ == "workspace:"@ && plan.workspace@ == id@ && plan.suffix@ == ":create"@); // checks workspace_creation_id with workspace_lease_choice_client::creation_id_uses_the_exact_workspace in workspace_scoped_evidence::creation_route_refuses_mismatched_observation
}

pub fn creation_resumes_only_the_observed_incumbent(lease: ActiveOpLease) {
    let ghost original = lease;
    let missing = creation_result(LeasePlan::Resume, None);
    let matched = creation_result(LeasePlan::Resume, Some(lease));
    let declined = creation_result(LeasePlan::Decline, None);
    assert(missing == Err(()) && matched == Ok(Some(original)) && declined == Ok(None)); // checks workspace_creation_result with workspace_lease_choice_client::creation_resumes_only_the_observed_incumbent in workspace_scoped_evidence::creation_route_refuses_mismatched_observation
}

pub fn removal_accepts_the_exact_restart_and_refuses_resume(lease: ActiveOpLease) {
    let ghost original = lease;
    let restart = removal_result(LeasePlan::Restart(lease));
    let resume = removal_result(LeasePlan::Resume);
    let decline = removal_result(LeasePlan::Decline);
    assert(restart == Ok(Some(original)) && resume == Err(()) && decline == Ok(None)); // checks workspace_removal_result with workspace_lease_choice_client::removal_accepts_the_exact_restart_and_refuses_resume in workspace_scoped_evidence::creation_route_refuses_mismatched_observation
}

pub fn removal_prefix_keeps_the_exact_tail() {
    let tail = removal_suffix(&[11, 22, 33], &[11, 22]);
    let absent = removal_suffix(&[11, 22, 33], &[11, 23]);
    assert((tail matches Some(bytes) && bytes@ =~= seq![33u8]) && absent is None); // checks removal_suffix_rule with workspace_lease_choice_client::removal_prefix_keeps_the_exact_tail in workspace_scoped_evidence::removal_restart_uses_the_incumbent_write_fence
}

pub fn removal_identity_keeps_the_selected_tag(workspace: &str, raw: &str)
    requires
        raw@.len() > 0,
        vstd::utf8::encode_utf8(raw@) ==
            vstd::utf8::encode_utf8("workspace:"@ + workspace@) + b":remove:"@ + seq![b'1'],
{
    let identity = scoped_removal_identity(workspace, raw);
    let ghost prefix = vstd::utf8::encode_utf8("workspace:"@ + workspace@);
    let ghost bytes = vstd::utf8::encode_utf8(raw@);
    let ghost tail = bytes.skip(prefix.len() as int);
    assert(bytes.take(prefix.len() as int) =~= prefix);
    assert(tail =~= b":remove:"@ + seq![b'1']);
    assert(tail.take(b":remove:"@.len() as int) =~= b":remove:"@);
    assert(tail.skip(b":remove:"@.len() as int) =~= seq![b'1']);
    assert(identity == Some(RemovalIdentity::Revision(1))); // checks scoped_removal_identity_rule with workspace_lease_choice_client::removal_identity_keeps_the_selected_tag in workspace_scoped_evidence::removal_restart_uses_the_incumbent_write_fence
}

pub fn removal_inputs_use_the_write_fence(workspace: &str, incumbent: &ActiveOpLease) {
    let input = scoped_removal_inputs(
        workspace, WorkspaceStatus::Removing, 8, incumbent, ObservedCustody::Memory, false,
    );
    let ghost expected = "workspace:"@ + workspace@ + ":remove-after:"@
        + unsigned_decimal_representation(lease_facts(incumbent).2);
    assert(input.successor_id@ == expected); // checks scoped_removal_snapshot with workspace_lease_choice_client::removal_inputs_use_the_write_fence in workspace_scoped_evidence::removal_restart_uses_the_incumbent_write_fence
}

pub fn pinned_removal_stays_on_the_current_attempt(
    workspace: &str, incumbent: &ActiveOpLease, request: ClaimRequest,
) {
    let result = plan_scoped_removal(
        workspace, WorkspaceStatus::Removing, 8, incumbent, ObservedCustody::Memory, true, request,
    );
    assert(!(result is Restart)); // checks scoped_removal_plan_rule with workspace_lease_choice_client::pinned_removal_stays_on_the_current_attempt in workspace_scoped_evidence::removal_restart_uses_the_incumbent_write_fence
}

}

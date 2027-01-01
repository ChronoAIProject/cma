use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn memory_mutation_fence_rule(origin: u64, authority: u64, result: bool) -> bool {
    result == (0 < origin <= authority)
}

pub open spec fn memory_origin_horizon_rule(
    origin: u64, last_origin: Option<u64>, result: bool,
) -> bool {
    result == (last_origin is None || last_origin is Some && last_origin->0 < origin)
}

pub open spec fn memory_replay_parent_rule(
    workspace: bool, action: &str, recorded_barrier: u64, current_barrier: u64,
    recorded_rank: u64, current_rank: u64, descendants_blocked: bool, result: bool,
) -> bool {
    result == (recorded_barrier == current_barrier &&
        (workspace ==> recorded_rank == current_rank &&
                        (action@ == "remove_workspace"@ ==> descendants_blocked)))
}

pub open spec fn memory_same_receiver_fields(observed: MemoryReceiver<'_>, expected: MemoryReceiver<'_>) -> bool {
    &&& observed.sandbox@ == expected.sandbox@
    &&& observed.generation == expected.generation
    &&& observed.home@ == expected.home@
    &&& observed.boot@ == expected.boot@
}

pub open spec fn memory_same_receiver_rule(
    observed: Option<MemoryReceiver<'_>>, expected: Option<MemoryReceiver<'_>>, result: bool,
) -> bool {
    result == (observed is None && expected is None ||
               observed is Some && expected is Some && memory_same_receiver_fields(observed->0, expected->0))
}

pub open spec fn memory_successor_receiver_rule(
    runtime: bool, action: &str, authority: u64, current_fence: u64,
    prior: Option<MemoryReceiver<'_>>, next: Option<MemoryReceiver<'_>>, result: bool,
) -> bool {
    result == (runtime && authority > current_fence &&
        (action@ == "bootstrap"@ || action@ == "bootstrap_prepared_runtime"@ ||
         action@ == "restore_and_reopen_batch"@) &&
        prior is Some && next is Some &&
        prior->0.sandbox@ == next->0.sandbox@ &&
        prior->0.home@ == next->0.home@ &&
        prior->0.boot@ != next->0.boot@ &&
        prior->0.generation <= next->0.generation)
}

pub open spec fn prepared_slot_authority_rule(
    authority: u64, runtime_fence: u64, workspace_fence: u64, slot_fence: u64,
    workspace_superseded: bool, result: Option<PreparedSlotAuthorityRefusal>,
) -> bool {
    let stale = authority < runtime_fence || authority < workspace_fence || authority < slot_fence;
    &&& (result == Some(PreparedSlotAuthorityRefusal::InvalidFence)) == (authority == 0)
    &&& (result == Some(PreparedSlotAuthorityRefusal::StaleFence)) == (authority > 0 && stale)
    &&& (result == Some(PreparedSlotAuthorityRefusal::WorkspaceSuperseded)) ==
        (authority > 0 && !stale && workspace_superseded)
    &&& (result is None) == (authority > 0 && !stale && !workspace_superseded)
}

pub open spec fn prepared_slot_receipt_rule(
    proof: PreparedSlotOpen<'_>, result: bool,
) -> bool {
    let binding = proof.retained_binding;
    let receiver = proof.retained_receiver;
    result == (binding is Some && (binding->0).0@ == proof.workspace@ && (binding->0).1@ == proof.slot@
        && proof.action@ == "open_agent_complete"@
        && proof.retained_barrier == proof.current_barrier
        && receiver is Some && memory_same_receiver_fields(receiver->0, proof.receiver)
        && proof.succeeded
        && proof.latest_operation is Some && proof.latest_operation->0@ == proof.operation@)
}

pub open spec fn memory_mutation_scope_equal(
    expected: MemoryMutationScope<'_>, observed: MemoryMutationScope<'_>,
) -> bool {
    match (expected, observed) {
        (MemoryMutationScope::Runtime, MemoryMutationScope::Runtime) => true,
        (MemoryMutationScope::Credential, MemoryMutationScope::Credential) => true,
        (MemoryMutationScope::Workspace(left), MemoryMutationScope::Workspace(right)) =>
            left@ == right@,
        (MemoryMutationScope::Agent(lw, ls), MemoryMutationScope::Agent(rw, rs)) =>
            lw@ == rw@ && ls@ == rs@,
        _ => false,
    }
}

pub open spec fn memory_cached_replay_key_rule(
    retained: MemoryMutationKey<'_>, incoming: MemoryMutationKey<'_>, result: bool,
) -> bool {
    result == (memory_mutation_scope_equal(retained.scope, incoming.scope)
        && retained.action@ == incoming.action@
        && retained.originating_fence == incoming.originating_fence
        && retained.fingerprint@ == incoming.fingerprint@)
}

pub open spec fn memory_mutation_preflight_rule(
    presented: u64, retained: u64, target_superseded: bool, parent_blocked: bool,
    result: Option<MemoryMutationPreflightRefusal>,
) -> bool {
    &&& (result == Some(MemoryMutationPreflightRefusal::StaleFence(retained))) == (presented < retained)
    &&& (result == Some(MemoryMutationPreflightRefusal::Superseded)) ==
        (presented >= retained && (target_superseded || parent_blocked))
    &&& (result is None) == (presented >= retained && !target_superseded && !parent_blocked)
}

pub open spec fn memory_parent_changed(expected: &str, observed: Option<&str>) -> bool {
    observed is Some && observed->0@ != expected@
}

pub open spec fn memory_target_superseded_rule(
    scope: MemoryMutationScope<'_>, action: &str, removed: bool,
    bound: Option<&str>, purged: Option<&str>, planned: Option<&str>, result: bool,
) -> bool {
    result == match scope {
        MemoryMutationScope::Agent(workspace, _) =>
            removed || memory_parent_changed(workspace, bound)
                || memory_parent_changed(workspace, purged)
                || memory_parent_changed(workspace, planned)
                || purged is Some && action@ != "purge_agent_slot"@ && action@ != "stop_agent"@,
        MemoryMutationScope::Workspace(_) => removed && action@ != "remove_workspace"@,
        _ => false,
    }
}

pub open spec fn memory_receiver_action_rule(action: &str, result: bool) -> bool {
    result == (action@ == "bootstrap"@ || action@ == "restore_and_reopen_batch"@
        || action@ == "prepare_agent_resources"@ || action@ == "restart_agent"@
        || action@ == "open_agent_complete"@ || action@ == "stop_agent"@
        || action@ == "rotate_credential"@)
}

pub open spec fn memory_mutation_followup_rule(
    action: &str, executed: bool, succeeded: bool, result: MemoryMutationFollowup,
) -> bool {
    &&& (result is AppliedReopen <==> succeeded && executed && action@ == "restore_and_reopen_batch"@)
    &&& (result is AppliedOther <==> succeeded && executed && action@ != "restore_and_reopen_batch"@)
    &&& (result is AgentReplay <==> succeeded && !executed
        && (action@ == "open_agent_complete"@ || action@ == "prepare_agent_resources"@
            || action@ == "restart_agent"@ || action@ == "restore_and_reopen_batch"@))
}

pub open spec fn memory_replayed_agent_fence_rule(
    running: bool,
    agent_boot: &str,
    runtime_boot: &str,
    agent_operation: &str,
    replay_operation: &str,
    retained_fence: u64,
    admitted_fence: u64,
    result: Option<u64>,
) -> bool {
    &&& (result is Some <==> running && agent_boot@ == runtime_boot@
        && agent_operation@ == replay_operation@)
    &&& (result is Some ==> result->0 >= retained_fence && result->0 >= admitted_fence
        && (result->0 == retained_fence || result->0 == admitted_fence))
}

pub open spec fn memory_workspace_descendant_access_rule(
    action: &str, completion: Option<bool>, result: Option<bool>,
) -> bool {
    &&& (result == Some(false) <==> action@ == "remove_workspace"@ && completion is None)
    &&& (result == Some(true) <==> action@ == "initialize_workspace"@ && completion == Some(true))
}

pub open spec fn memory_mutation_receipt_limit_rule(count: usize, result: bool) -> bool {
    result == (256 < count)
}


pub open spec fn memory_name_byte(byte: u8) -> bool {
    (48 <= byte <= 57) || (65 <= byte <= 90) || (97 <= byte <= 122)
        || byte == 45u8 || byte == 95u8 || byte == 46u8
}

pub open spec fn memory_name_shape(value: Seq<u8>) -> bool {
    &&& value.len() > 0
    &&& !(value.len() == 1 && value[0] == 46u8)
    &&& !(value.len() == 2 && value[0] == 46u8 && value[1] == 46u8)
}

pub open spec fn memory_safe_name_rule(value: Seq<u8>, valid: bool) -> bool {
    valid <==> memory_name_shape(value)
        && (forall|i:int| 0 <= i < value.len() ==> memory_name_byte(#[trigger] value[i]))
}

pub open spec fn memory_safe_identity_rule(value: Seq<u8>, valid: bool) -> bool {
    valid <==> value.len() <= 64 && (value.len() == 0 || value[0] != 46u8) && memory_safe_name_rule(value, true)
}

pub open spec fn memory_owner_slot_rule(owner: Option<&str>, slot: Option<&str>, valid: bool) -> bool {
    valid <==> (owner is Some && slot is Some && slot->0@ == owner->0@)
}

pub open spec fn memory_status_identity_rule(
    sandbox: &str, generation: u64, home: &str,
    requested_sandbox: &str, requested_generation: u64, requested_home: &str, valid: bool,
) -> bool {
    valid <==> (sandbox@ == requested_sandbox@ && generation == requested_generation && home@ == requested_home@)
}

pub open spec fn memory_purge_admission_rule(
    slot: &str, target: Option<(&str, &str)>, binding: MemoryPurgeBinding<'_>, target_exists: Option<bool>,
    admission: MemoryPurgeAdmission,
) -> bool {
    admission == if !memory_safe_identity_rule(slot.spec_bytes(), true) {
        MemoryPurgeAdmission::InvalidSlot
    } else if target is None {
        MemoryPurgeAdmission::Purge
    } else {
        let (workspace, name) = target->0;
        if !memory_safe_identity_rule(workspace.spec_bytes(), true) || !memory_safe_identity_rule(name.spec_bytes(), true) {
            MemoryPurgeAdmission::InvalidWorktree
        } else {
            match binding {
                MemoryPurgeBinding::NotObserved => MemoryPurgeAdmission::ReadBinding,
                MemoryPurgeBinding::Found(recorded_workspace, recorded_name) =>
                    if recorded_workspace@ == workspace@ && recorded_name@ == name@ {
                        MemoryPurgeAdmission::Purge
                    } else { MemoryPurgeAdmission::Conflict },
                MemoryPurgeBinding::Missing => match target_exists {
                    None => MemoryPurgeAdmission::ReadTarget,
                    Some(true) => MemoryPurgeAdmission::Conflict,
                    Some(false) => MemoryPurgeAdmission::Purge,
                },
            }
        }
    }
}

pub open spec fn workspace_removal_route_rule(id: &str, name: &str, observation: WorkspaceRemovalObservation<'_>, route: WorkspaceRemovalRoute) -> bool {
    route == if !memory_safe_identity_rule(id.spec_bytes(), true) || !memory_safe_identity_rule(name.spec_bytes(), true) {
        WorkspaceRemovalRoute::InvalidIdentity
    } else {
        match observation {
            WorkspaceRemovalObservation::Unobserved => WorkspaceRemovalRoute::ReadName,
            WorkspaceRemovalObservation::Named(recorded) =>
                if recorded@ == id@ { WorkspaceRemovalRoute::Continue } else { WorkspaceRemovalRoute::ForeignLineage },
            WorkspaceRemovalObservation::OtherNamesUnobserved => WorkspaceRemovalRoute::ReadOtherNames,
            WorkspaceRemovalObservation::OtherName(matching) =>
                if matching is Some && workspace_removal_lineage_rule(id, matching->0, true) {
                    WorkspaceRemovalRoute::ForeignName
                } else { WorkspaceRemovalRoute::Continue },
        }
    }
}

pub open spec fn workspace_removal_lineage_rule(id: &str, recorded: &str, matches: bool) -> bool {
    matches <==> id@ == recorded@
}

pub open spec fn workspace_removal_binding_rule(target: &str, recorded: &str, requested: bool, valid: bool) -> bool {
    valid <==> ((target@ == recorded@) == requested)
}

pub open spec fn workspace_removal_purged_rule(target: &str, observed: Option<&str>, valid: bool) -> bool {
    valid <==> (observed is Some && observed->0@ == target@)
}

pub open spec fn memory_attachment_scope_rule(
    expected: MemoryAttachmentScope<'_, Option<u128>>, retained: MemoryAttachmentScope<'_, u128>, valid: bool,
) -> bool {
    valid <==> ((expected.runtime@, expected.slot@, expected.fence, expected.boot@, expected.operation@, expected.conversation@)
        == (retained.runtime@, retained.slot@, retained.fence, retained.boot@, retained.operation@, retained.conversation@)
        && (expected.stream is None || expected.stream == Some(retained.stream)))
}

pub open spec fn memory_attachment_live_rule(running: bool, boot: &str, current_boot: &str, conversation: &str, requested: &str, valid: bool) -> bool {
    valid <==> (running && boot@ == current_boot@ && conversation@ == requested@)
}

pub open spec fn memory_attachment_fence_rule(requested: u64, accepted: u64, connection: u64, refusal: Option<u64>) -> bool {
    let current = if accepted >= connection { accepted } else { connection };
    refusal == if requested < current { Some(current) } else { None }
}

pub open spec fn memory_attachment_worktree_rule(slot: &str, observed_slot: &str, path: &str, observed_path: &str, valid: bool) -> bool {
    valid <==> ((slot@, path@) == (observed_slot@, observed_path@))
}

pub open spec fn memory_workspace_scope_rule(workspace: Option<&str>, selected: Option<&str>) -> bool {
    selected == if workspace is Some && memory_safe_identity_rule(workspace->0.spec_bytes(), true) { workspace } else { None }
}

#[verifier::prophetic]
pub open spec fn prepared_slot_observation_unique<'a, F: FnOnce() -> Option<PreparedSlotOpen<'a>>>(observe: F) -> bool {
    forall|left: Option<PreparedSlotOpen<'a>>, right: Option<PreparedSlotOpen<'a>>|
        observe.ensures((), left) && observe.ensures((), right) ==> left == right
}

#[verifier::prophetic]
pub open spec fn prepared_slot_verification_rule<'a, F: FnOnce() -> Option<PreparedSlotOpen<'a>>>(
    authority: u64, runtime_fence: u64, workspace_fence: u64, slot_fence: u64,
    workspace_superseded: bool, observe: F, result: PreparedSlotVerification,
) -> bool {
    let stale = authority < runtime_fence || authority < workspace_fence || authority < slot_fence;
    if authority == 0 {
        result == PreparedSlotVerification::Fence(PreparedSlotAuthorityRefusal::InvalidFence)
    } else if stale {
        result == PreparedSlotVerification::Fence(PreparedSlotAuthorityRefusal::StaleFence)
    } else if workspace_superseded {
        result == PreparedSlotVerification::Fence(PreparedSlotAuthorityRefusal::WorkspaceSuperseded)
    } else {
        exists|receipt: Option<PreparedSlotOpen<'a>>| #[trigger] observe.ensures((), receipt)
            && result == match receipt {
                None => PreparedSlotVerification::MissingReceipt,
                Some(receipt) => if prepared_slot_receipt_rule(receipt, true) {
                    PreparedSlotVerification::Accepted
                } else {
                    PreparedSlotVerification::ReceiptMismatch
                },
            }
    }
}

pub open spec fn memory_home_authority_rule(previous_sandbox: &str, next_sandbox: &str, previous_generation: u64, next_generation: u64, allowed: bool) -> bool {
    allowed <==> (previous_sandbox@ == next_sandbox@ && previous_generation <= next_generation)
}

pub open spec fn memory_home_identity_rule(observed: Option<&str>, result: Option<&str>) -> bool {
    result == if observed is Some && observed->0@.len() > 0 { observed } else { None }
}

pub open spec fn memory_command_bounds_rule(timeout: u64, total_timeout: u64, output_limit: u32, valid: bool) -> bool {
    valid <==> (0 < timeout <= 600 && timeout <= total_timeout <= 1800 && output_limit > 0)
}

pub open spec fn memory_credential_plan_rule(value: Seq<u8>, generation: Option<u64>, bound_route: bool, result: MemoryCredentialPlanAdmission) -> bool {
    let valid = 0 < value.len() <= 64 * 1024
        && (forall |i: int| 0 <= i < value.len() ==> (#[trigger] value[i]) != 13u8 && value[i] != 10u8)
        && generation != Some(0u64);
    result == if !valid {
        MemoryCredentialPlanAdmission::Invalid
    } else if bound_route {
        MemoryCredentialPlanAdmission::UnsupportedRoute
    } else {
        MemoryCredentialPlanAdmission::Accepted
    }
}

#[verifier::prophetic]
pub open spec fn memory_credential_equality_unique<F: FnOnce() -> bool>(same_plan: F) -> bool {
    !(same_plan.ensures((), true) && same_plan.ensures((), false))
}

#[verifier::prophetic]
pub open spec fn memory_credential_replacement_rule<F: FnOnce() -> bool>(
    previous: Option<u64>, current: Option<u64>, same_plan: F, result: MemoryCredentialReplacement,
) -> bool {
    if previous is Some && current is None {
        result == MemoryCredentialReplacement::MissingGeneration
    } else if previous is Some && current is Some && current->0 < previous->0 {
        result == MemoryCredentialReplacement::Backwards
    } else if previous is Some && current == previous {
        (result == MemoryCredentialReplacement::Accepted && same_plan.ensures((), true))
            || (result == MemoryCredentialReplacement::Reused && same_plan.ensures((), false))
    } else {
        result == MemoryCredentialReplacement::Accepted
    }
}
}

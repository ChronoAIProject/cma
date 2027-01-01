//! Mutation authority and exact replay decisions over the retained ledger observations.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("memory_authority_policy_spec.rs");

// Rule — A mutation carries a positive origin no newer than its authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_mutation_fence_rule(origin, authority, result)))]
pub fn memory_mutation_fence_valid(origin: u64, authority: u64) -> bool {
    origin != 0 && origin <= authority
}

// Rule — A fresh mutation must advance the last accepted origin for its action.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_origin_horizon_rule(origin, last_origin, result)))]
pub fn memory_origin_after_horizon(origin: u64, last_origin: Option<u64>) -> bool {
    match last_origin {
        Some(previous) => origin > previous,
        None => true,
    }
}

// Rule — Replay requires the same parent barrier. Workspace replay must also
// be the latest admission, and a replayed removal must still block descendants.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_replay_parent_rule(workspace, action, recorded_barrier, current_barrier, recorded_rank, current_rank, descendants_blocked, result)))]
pub fn memory_replay_parent_current(
    workspace: bool,
    action: &str,
    recorded_barrier: u64,
    current_barrier: u64,
    recorded_rank: u64,
    current_rank: u64,
    descendants_blocked: bool,
) -> bool {
    recorded_barrier == current_barrier
        && (!workspace
            || (recorded_rank == current_rank
                && (action != "remove_workspace" || descendants_blocked)))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct MemoryReceiver<'a> {
    pub sandbox: &'a str,
    pub generation: u64,
    pub home: &'a str,
    pub boot: &'a str,
}

// Rule — Receiver identity is exact in all four fields. Two absent receivers
// describe the same unbound operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_same_receiver_rule(observed, expected, result)))]
pub fn memory_same_receiver(
    observed: Option<MemoryReceiver<'_>>,
    expected: Option<MemoryReceiver<'_>>,
) -> bool {
    match (observed, expected) {
        (None, None) => true,
        (Some(observed), Some(expected)) => {
            observed.sandbox == expected.sandbox
                && observed.generation == expected.generation
                && observed.home == expected.home
                && observed.boot == expected.boot
        }
        _ => false,
    }
}

// Rule — Only restartable runtime actions can execute on a successor. The
// successor must have the same Sandbox and home, a different boot, a
// nondecreasing generation and a strictly advanced authority fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_successor_receiver_rule(runtime, action, authority, current_fence, prior, next, result)))]
pub fn memory_successor_receiver(
    runtime: bool,
    action: &str,
    authority: u64,
    current_fence: u64,
    prior: Option<MemoryReceiver<'_>>,
    next: Option<MemoryReceiver<'_>>,
) -> bool {
    runtime
        && (action == "bootstrap"
            || action == "bootstrap_prepared_runtime"
            || action == "restore_and_reopen_batch")
        && authority > current_fence
        && match (prior, next) {
            (Some(prior), Some(next)) => {
                next.sandbox == prior.sandbox
                    && next.home == prior.home
                    && next.boot != prior.boot
                    && next.generation >= prior.generation
            }
            _ => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreparedSlotAuthorityRefusal {
    InvalidFence,
    StaleFence,
    WorkspaceSuperseded,
}

// Rule — Require a nonzero fence current in all three ledgers before accepting the workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_slot_authority_rule(authority, runtime_fence, workspace_fence, slot_fence, workspace_superseded, result)))]
pub fn prepared_slot_authority_refusal(
    authority: u64,
    runtime_fence: u64,
    workspace_fence: u64,
    slot_fence: u64,
    workspace_superseded: bool,
) -> Option<PreparedSlotAuthorityRefusal> {
    if authority == 0 {
        Some(PreparedSlotAuthorityRefusal::InvalidFence)
    } else if authority < runtime_fence || authority < workspace_fence || authority < slot_fence {
        Some(PreparedSlotAuthorityRefusal::StaleFence)
    } else if workspace_superseded {
        Some(PreparedSlotAuthorityRefusal::WorkspaceSuperseded)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedSlotOpen<'a> {
    pub workspace: &'a str,
    pub slot: &'a str,
    pub retained_binding: Option<(&'a str, &'a str)>,
    pub action: &'a str,
    pub retained_barrier: u64,
    pub current_barrier: u64,
    pub retained_receiver: Option<MemoryReceiver<'a>>,
    pub receiver: MemoryReceiver<'a>,
    pub succeeded: bool,
    pub latest_operation: Option<&'a str>,
    pub operation: &'a str,
}

// Rule — A prepared slot needs its latest successful open on the same receiver and parent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_slot_receipt_rule(proof, result)))]
pub fn prepared_slot_receipt_matches(proof: PreparedSlotOpen<'_>) -> bool {
    matches!(proof.retained_binding, Some((workspace, slot))
        if workspace == proof.workspace && slot == proof.slot)
        && proof.action == "open_agent_complete"
        && proof.retained_barrier == proof.current_barrier
        && memory_same_receiver(proof.retained_receiver, Some(proof.receiver))
        && proof.succeeded
        && matches!(proof.latest_operation, Some(latest) if latest == proof.operation)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum MemoryMutationScope<'a> {
    Runtime,
    Workspace(&'a str),
    Agent(&'a str, &'a str),
    Credential,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct MemoryMutationKey<'a> {
    pub scope: MemoryMutationScope<'a>,
    pub action: &'a str,
    pub originating_fence: u64,
    pub fingerprint: &'a str,
}

// Rule — Reuse an installed mutation key only for its exact scope, payload and origin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_cached_replay_key_rule(retained, incoming, result)))]
pub fn memory_cached_replay_key_matches(
    retained: MemoryMutationKey<'_>,
    incoming: MemoryMutationKey<'_>,
) -> bool {
    if retained.action != incoming.action
        || retained.originating_fence != incoming.originating_fence
        || retained.fingerprint != incoming.fingerprint
    {
        return false;
    }
    match (retained.scope, incoming.scope) {
        (MemoryMutationScope::Runtime, MemoryMutationScope::Runtime)
        | (MemoryMutationScope::Credential, MemoryMutationScope::Credential) => true,
        (MemoryMutationScope::Workspace(retained), MemoryMutationScope::Workspace(incoming)) => {
            retained == incoming
        }
        (
            MemoryMutationScope::Agent(retained_workspace, retained_slot),
            MemoryMutationScope::Agent(incoming_workspace, incoming_slot),
        ) => retained_workspace == incoming_workspace && retained_slot == incoming_slot,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryMutationPreflightRefusal {
    StaleFence(u64),
    Superseded,
}

// Rule — A stale scope fence takes precedence over either parent refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_mutation_preflight_rule(presented, retained, target_superseded, parent_blocked, result)))]
pub fn memory_mutation_preflight_refusal(
    presented: u64,
    retained: u64,
    target_superseded: bool,
    parent_blocked: bool,
) -> Option<MemoryMutationPreflightRefusal> {
    if presented < retained {
        Some(MemoryMutationPreflightRefusal::StaleFence(retained))
    } else if target_superseded || parent_blocked {
        Some(MemoryMutationPreflightRefusal::Superseded)
    } else {
        None
    }
}

// Rule — A changed parent or a removed workspace supersedes the slot's authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_target_superseded_rule(scope, action, removed, bound, purged, planned, result)))]
pub fn memory_target_superseded(
    scope: MemoryMutationScope<'_>,
    action: &str,
    removed: bool,
    bound: Option<&str>,
    purged: Option<&str>,
    planned: Option<&str>,
) -> bool {
    match scope {
        MemoryMutationScope::Agent(workspace, _) => {
            removed
                || matches!(bound, Some(parent) if parent != workspace)
                || matches!(purged, Some(parent) if parent != workspace)
                || matches!(planned, Some(parent) if parent != workspace)
                || purged.is_some() && action != "purge_agent_slot" && action != "stop_agent"
        }
        MemoryMutationScope::Workspace(_) => action != "remove_workspace" && removed,
        MemoryMutationScope::Runtime | MemoryMutationScope::Credential => false,
    }
}

// Rule — Retain receiver identity only for the actions bound to a live incarnation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_receiver_action_rule(action, result)))]
pub fn memory_action_binds_receiver(action: &str) -> bool {
    action == "bootstrap"
        || action == "restore_and_reopen_batch"
        || action == "prepare_agent_resources"
        || action == "restart_agent"
        || action == "open_agent_complete"
        || action == "stop_agent"
        || action == "rotate_credential"
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryMutationFollowup {
    Ignore,
    AppliedReopen,
    AppliedOther,
    AgentReplay,
}

// Rule — Only successful execution can lose a response. A successful replay can
// refresh Agent authority only for the operations that establish an Agent process.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_mutation_followup_rule(action, executed, succeeded, result)))]
pub fn memory_mutation_followup(
    action: &str,
    executed: bool,
    succeeded: bool,
) -> MemoryMutationFollowup {
    if !succeeded {
        return MemoryMutationFollowup::Ignore;
    }
    if executed {
        return if action == "restore_and_reopen_batch" {
            MemoryMutationFollowup::AppliedReopen
        } else {
            MemoryMutationFollowup::AppliedOther
        };
    }
    if action == "open_agent_complete"
        || action == "prepare_agent_resources"
        || action == "restart_agent"
        || action == "restore_and_reopen_batch"
    {
        MemoryMutationFollowup::AgentReplay
    } else {
        MemoryMutationFollowup::Ignore
    }
}

// Rule — A matching running Agent retains at least its current fence when replay is admitted.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_replayed_agent_fence_rule(running, agent_boot, runtime_boot, agent_operation, replay_operation, retained_fence, admitted_fence, result)))]
pub fn memory_replayed_agent_fence(
    running: bool,
    agent_boot: &str,
    runtime_boot: &str,
    agent_operation: &str,
    replay_operation: &str,
    retained_fence: u64,
    admitted_fence: u64,
) -> Option<u64> {
    if running && agent_boot == runtime_boot && agent_operation == replay_operation {
        Some(if retained_fence < admitted_fence {
            admitted_fence
        } else {
            retained_fence
        })
    } else {
        None
    }
}

// Rule — Removal blocks descendants before the effect. Initialization unblocks
// descendants only after its successful result has been encoded.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_workspace_descendant_access_rule(action, completion, result)))]
pub fn memory_workspace_descendant_access(action: &str, completion: Option<bool>) -> Option<bool> {
    match completion {
        None if action == "remove_workspace" => Some(false),
        Some(true) if action == "initialize_workspace" => Some(true),
        _ => None,
    }
}

// Rule — Retain the newest 256 completions for each mutation scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_mutation_receipt_limit_rule(count, result)))]
pub fn memory_mutation_receipt_limit_exceeded(count: usize) -> bool {
    count > 256
}

/// Names are nonempty ASCII components, excluding the two relative directory names.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures memory_safe_name_rule(value@, valid)))]
pub fn memory_safe_name(value: &[u8]) -> bool {
    if value.is_empty() || (value.len() == 1 && value[0] == b'.')
        || (value.len() == 2 && value[0] == b'.' && value[1] == b'.') {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= value.len(), memory_name_shape(value@),
            forall|i:int| 0 <= i < index ==> memory_name_byte(#[trigger] value@[i]),
        decreases value.len() - index,
    ))]
    while index < value.len() {
        let byte = value[index];
        if !(byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')) {
            return false;
        }
        index += 1;
    }
    true
}

/// Identity components additionally have a 64-byte limit and no leading dot.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures memory_safe_identity_rule(value@, valid)))]
pub fn memory_safe_identity(value: &[u8]) -> bool {
    value.len() <= 64 && (value.is_empty() || value[0] != b'.') && memory_safe_name(value)
}

/// The current owner, when present, must refer to the exact requested Agent slot.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures memory_owner_slot_rule(owner, slot, valid)))]
pub fn memory_owner_slot(owner: Option<&str>, slot: Option<&str>) -> bool {
    match (owner, slot) {
        (Some(owner), Some(slot)) => owner == slot,
        _ => false,
    }
}

/// Inspect only the original sandbox, generation and Home identity requested by the caller.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures memory_status_identity_rule(sandbox, generation, home, requested_sandbox, requested_generation, requested_home, valid)))]
pub fn memory_status_identity(
    sandbox: &str, generation: u64, home: &str,
    requested_sandbox: &str, requested_generation: u64, requested_home: &str,
) -> bool {
    sandbox == requested_sandbox && generation == requested_generation && home == requested_home
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum MemoryPurgeBinding<'a> {
    NotObserved,
    Missing,
    Found(&'a str, &'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryPurgeAdmission {
    InvalidSlot,
    InvalidWorktree,
    ReadBinding,
    ReadTarget,
    Conflict,
    Purge,
}

/// Authorize the exact purge target before any slot or worktree removal.
/// A recorded binding wins; a target-existence observation is required only if it is absent.
#[cfg_attr(verus_keep_ghost, verus_spec(admission => ensures memory_purge_admission_rule(slot, target, binding, target_exists, admission)))]
pub fn memory_purge_admission(
    slot: &str, target: Option<(&str, &str)>, binding: MemoryPurgeBinding<'_>, target_exists: Option<bool>,
) -> MemoryPurgeAdmission {
    use MemoryPurgeAdmission::*;
    if !memory_safe_identity(slot.as_bytes()) {
        return InvalidSlot;
    }
    let Some((workspace, name)) = target else { return Purge; };
    if !memory_safe_identity(workspace.as_bytes()) || !memory_safe_identity(name.as_bytes()) {
        return InvalidWorktree;
    }
    match binding {
        MemoryPurgeBinding::NotObserved => ReadBinding,
        MemoryPurgeBinding::Found(recorded_workspace, recorded_name) => {
            if recorded_workspace == workspace && recorded_name == name { Purge } else { Conflict }
        }
        MemoryPurgeBinding::Missing => match target_exists {
            None => ReadTarget,
            Some(true) => Conflict,
            Some(false) => Purge,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum WorkspaceRemovalObservation<'a> {
    Unobserved,
    Named(&'a str),
    OtherNamesUnobserved,
    OtherName(Option<&'a str>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceRemovalRoute {
    InvalidIdentity,
    ReadName,
    ReadOtherNames,
    ForeignLineage,
    ForeignName,
    Continue,
}

/// The original removal identity must stay bound to its retained name.
/// Only a missing named row permits examining the remaining lineages.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures workspace_removal_route_rule(id, name, observation, route)))]
pub fn workspace_removal_route(id: &str, name: &str, observation: WorkspaceRemovalObservation<'_>) -> WorkspaceRemovalRoute {
    use WorkspaceRemovalRoute::*;
    if !memory_safe_identity(id.as_bytes()) || !memory_safe_identity(name.as_bytes()) {
        return InvalidIdentity;
    }
    match observation {
        WorkspaceRemovalObservation::Unobserved => ReadName,
        WorkspaceRemovalObservation::Named(recorded) => {
            if recorded == id { Continue } else { ForeignLineage }
        }
        WorkspaceRemovalObservation::OtherNamesUnobserved => ReadOtherNames,
        WorkspaceRemovalObservation::OtherName(matching) => match matching {
            Some(recorded) if workspace_removal_lineage_matches(id, recorded) => ForeignName,
            _ => Continue,
        },
    }
}

/// Select only the exact retained lineage during the original ordered map search.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures workspace_removal_lineage_rule(id, recorded, matches)))]
pub fn workspace_removal_lineage_matches(id: &str, recorded: &str) -> bool {
    id == recorded
}

/// Every retained bound slot belongs to the removal set exactly when its Workspace matches.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures workspace_removal_binding_rule(target, recorded, requested, valid)))]
pub fn workspace_removal_binding_matches(target: &str, recorded: &str, requested: bool) -> bool {
    (target == recorded) == requested
}

/// An unbound requested child must have the exact retained purge lineage.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures workspace_removal_purged_rule(target, observed, valid)))]
pub fn workspace_removal_purged_matches(target: &str, observed: Option<&str>) -> bool {
    match observed {
        Some(recorded) => target == recorded,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct MemoryAttachmentScope<'a, Stream> {
    pub runtime: &'a str,
    pub slot: &'a str,
    pub fence: u64,
    pub boot: &'a str,
    pub operation: &'a str,
    pub conversation: &'a str,
    pub stream: Stream,
}

/// A present stream in the attachment identity must be the exact retained stream.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures memory_attachment_scope_rule(expected, retained, valid)))]
pub fn memory_attachment_scope_matches(
    expected: MemoryAttachmentScope<'_, Option<u128>>,
    retained: MemoryAttachmentScope<'_, u128>,
) -> bool {
    expected.runtime == retained.runtime
        && expected.slot == retained.slot
        && expected.fence == retained.fence
        && expected.boot == retained.boot
        && expected.operation == retained.operation
        && expected.conversation == retained.conversation
        && match expected.stream { Some(stream) => stream == retained.stream, None => true }
}

/// Check the current process state and the exact requested conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures memory_attachment_live_rule(running, boot, current_boot, conversation, requested, valid)))]
pub fn memory_attachment_live(running: bool, boot: &str, current_boot: &str, conversation: &str, requested: &str) -> bool {
    running && boot == current_boot && conversation == requested
}

/// A connection may advance both retained fences, or reports their exact maximum.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures memory_attachment_fence_rule(requested, accepted, connection, refusal)))]
pub fn memory_attachment_stale_fence(requested: u64, accepted: u64, connection: u64) -> Option<u64> {
    let current = accepted.max(connection);
    if requested < current { Some(current) } else { None }
}

/// Locate only a Worktree retained for the requested slot and exact path.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures memory_attachment_worktree_rule(slot, observed_slot, path, observed_path, valid)))]
pub fn memory_attachment_worktree(slot: &str, observed_slot: &str, path: &str, observed_path: &str) -> bool {
    slot == observed_slot && path == observed_path
}


// Rule — The parent Workspace is exactly the supplied valid identity.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures memory_workspace_scope_rule(workspace, selected)))]
pub fn memory_workspace_scope(workspace: Option<&str>) -> Option<&str> {
    match workspace {
        Some(workspace) if memory_safe_identity(workspace.as_bytes()) => Some(workspace),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreparedSlotVerification {
    Fence(PreparedSlotAuthorityRefusal),
    MissingReceipt,
    ReceiptMismatch,
    Accepted,
}

// Rule — Preserve the first fence or Workspace refusal, and examine exactly
// the current prepared receipt only after every fence is admitted.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires prepared_slot_authority_rule(authority, runtime_fence, workspace_fence, slot_fence, workspace_superseded, None)
        ==> observe.requires(()) && prepared_slot_observation_unique(observe),
    ensures prepared_slot_verification_rule(authority, runtime_fence, workspace_fence, slot_fence, workspace_superseded, observe, result),
))]
pub fn prepared_slot_verification<'a>(
    authority: u64,
    runtime_fence: u64,
    workspace_fence: u64,
    slot_fence: u64,
    workspace_superseded: bool,
    observe: impl FnOnce() -> Option<PreparedSlotOpen<'a>>,
) -> PreparedSlotVerification {
    if let Some(refusal) = prepared_slot_authority_refusal(authority, runtime_fence, workspace_fence, slot_fence, workspace_superseded) {
        return PreparedSlotVerification::Fence(refusal);
    }
    match observe() {
        None => PreparedSlotVerification::MissingReceipt,
        Some(receipt) if prepared_slot_receipt_matches(receipt) => PreparedSlotVerification::Accepted,
        Some(_) => PreparedSlotVerification::ReceiptMismatch,
    }
}


// Rule — An existing Home can only stay with the same Sandbox at its current
// generation or move to a later generation of that Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures memory_home_authority_rule(previous_sandbox, next_sandbox, previous_generation, next_generation, allowed)))]
pub fn memory_home_authority_allows(previous_sandbox: &str, next_sandbox: &str, previous_generation: u64, next_generation: u64) -> bool {
    previous_sandbox == next_sandbox && previous_generation <= next_generation
}

// Rule — Use a supplied Home identity exactly when its original value is nonempty.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_home_identity_rule(observed, result)))]
pub fn memory_home_identity(observed: Option<&str>) -> Option<&str> {
    match observed {
        Some(identity) if !identity.is_empty() => Some(identity),
        _ => None,
    }
}


// Rule — The original command deadlines and output limit are all required.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures memory_command_bounds_rule(timeout, total_timeout, output_limit, valid)))]
pub fn memory_command_bounds_valid(timeout: u64, total_timeout: u64, output_limit: u32) -> bool {
    timeout > 0 && timeout <= 600 && total_timeout >= timeout && total_timeout <= 1_800 && output_limit > 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryCredentialPlanAdmission {
    Invalid,
    UnsupportedRoute,
    Accepted,
}

// Rule — Reject an invalid credential before classifying its bound route.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_credential_plan_rule(value@, generation, bound_route, result)))]
pub fn memory_credential_plan_admission(value: &[u8], generation: Option<u64>, bound_route: bool) -> MemoryCredentialPlanAdmission {
    use MemoryCredentialPlanAdmission::*;
    if value.len() == 0 || value.len() > 64 * 1024 {
        return Invalid;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= value.len(),
            0 < value.len() <= 64 * 1024,
            forall |i: int| 0 <= i < index ==> (#[trigger] value@[i]) != 13u8 && value@[i] != 10u8,
        decreases value.len() - index,
    ))]
    while index < value.len() {
        if value[index] == b'\r' || value[index] == b'\n' {
            return Invalid;
        }
        index += 1;
    }
    if generation == Some(0) {
        return Invalid;
    }
    if bound_route { UnsupportedRoute } else { Accepted }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryCredentialReplacement {
    Backwards,
    Reused,
    MissingGeneration,
    Accepted,
}

// Rule — Require an existing generation to be retained or advanced. The exact
// equality check is only needed when the installed generation is being reused.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires previous is Some && current == previous ==> same_plan.requires(()) && memory_credential_equality_unique(same_plan),
    ensures memory_credential_replacement_rule(previous, current, same_plan, result),
))]
pub fn memory_credential_replacement(
    previous: Option<u64>,
    current: Option<u64>,
    same_plan: impl FnOnce() -> bool,
) -> MemoryCredentialReplacement {
    use MemoryCredentialReplacement::*;
    match (previous, current) {
        (Some(previous), Some(current)) if current < previous => Backwards,
        (Some(previous), Some(current)) if current == previous && !same_plan() => Reused,
        (Some(_), None) => MissingGeneration,
        _ => Accepted,
    }
}

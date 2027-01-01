//! Exact identity checks for Hosted Wire receipts.
use cma_runtime_wire::browser::BrowserState;
use std::collections::HashSet;
use super::reply_policy::{hosted_git_revision_id_valid, hosted_command_receipts_match};
use cma_runtime_wire::runtime::CommandReceipt;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("control_correlation_policy_spec.rs");

// Rule — Only the requested path and a receipt at or below the caller's limit
// can pass the receipt to the content decoder.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_read_receipt_rule(requested_path, returned_path, maximum_bytes, returned_bytes, result)))]
pub fn file_read_receipt_matches(
    requested_path: &str,
    returned_path: &str,
    maximum_bytes: u64,
    returned_bytes: u64,
) -> bool {
    requested_path == returned_path && returned_bytes <= maximum_bytes
}

// Rule — A mutation receipt acknowledges the exact authority fence and operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hosted_mutation_receipt_rule(expected_fence, expected_id, actual_fence, actual_id, result)))]
pub fn hosted_mutation_receipt_matches(
    expected_fence: u64,
    expected_id: &str,
    actual_fence: u64,
    actual_id: &str,
) -> bool {
    expected_fence == actual_fence && expected_id == actual_id
}

// Rule — A prepared worktree binding must name the requested workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_slot_workspace_rule(workspace, retained, result)))]
pub fn prepared_slot_workspace_matches(workspace: &str, retained: &str) -> bool {
    workspace == retained
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum HostedReopenOutcome<'a> {
    Reopened(&'a str),
    Fault(&'a str),
}

// Rule — The reply consumes a requested slot and carries its exact reopened
// conversation or a nonempty fault code.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures hosted_reopen_outcome_rule(expected, outcome, valid)))]
pub fn hosted_reopen_outcome_matches(expected: Option<&str>, outcome: HostedReopenOutcome<'_>) -> bool {
    let Some(expected) = expected else {
        return false;
    };
    match outcome {
        HostedReopenOutcome::Reopened(conversation) => conversation == expected,
        HostedReopenOutcome::Fault(code) => !code.is_empty(),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HostedWorkspaceSource<'a> {
    PublicSnapshot(&'a str),
    Snapshot,
    None,
}

// Rule — A Stop receipt must name the requested slot and report no live processes.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures hosted_stop_receipt_rule(requested, observed, live_processes, valid)))]
pub fn hosted_stop_receipt_matches(requested: &str, observed: &str, live_processes: u32) -> bool {
    requested == observed && live_processes == 0
}

// Rule — A Reopen outcome must belong to the requested slot and conversation or carry its fault.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures hosted_reopen_receipt_rule(requested, observed, conversation, outcome, valid)))]
pub fn hosted_reopen_receipt_matches(
    requested: &str,
    observed: &str,
    conversation: &str,
    outcome: HostedReopenOutcome<'_>,
) -> bool {
    requested == observed && hosted_reopen_outcome_matches(Some(conversation), outcome)
}

// Rule — The transport receipt echoes both Workspace identity fields exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures hosted_transport_workspace_identity_rule(id, name, observed_id, observed_name, valid)))]
pub fn hosted_transport_workspace_identity_matches(
    id: &str, name: &str, observed_id: &str, observed_name: &str,
) -> bool {
    id == observed_id && name == observed_name
}

// Rule — A private snapshot provides a canonical object ID; a public snapshot echoes the request.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures hosted_transport_workspace_source_rule(source, observed, valid)))]
pub fn hosted_transport_workspace_source_matches(
    source: HostedWorkspaceSource<'_>, observed: Option<&str>,
) -> bool {
    match (source, observed) {
        (HostedWorkspaceSource::PublicSnapshot(requested), Some(actual)) => requested == actual,
        (HostedWorkspaceSource::Snapshot, Some(actual)) =>
            hosted_git_revision_id_valid(actual.as_bytes()),
        (HostedWorkspaceSource::None, None) => true,
        _ => false,
    }
}

// Rule — Prepared resources belong to the requested Agent slot.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures hosted_resource_slot_rule(requested, observed, valid)))]
pub fn hosted_resource_slot_matches(requested: &str, observed: &str) -> bool {
    requested == observed
}

// Rule — A Worktree operation is required and must echo a requested operation when supplied.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures hosted_resource_operation_rule(requested, observed, valid)))]
pub fn hosted_resource_operation_matches(requested: Option<&str>, observed: Option<&str>) -> bool {
    let Some(observed) = observed else {
        return false;
    };
    match requested {
        Some(requested) => requested == observed,
        None => true,
    }
}

// Rule — Return a canonical Git object and echo the request when it names an exact object.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures hosted_resource_base_rule(requested, observed, valid)))]
pub fn hosted_resource_base_matches(requested: &str, observed: &str) -> bool {
    let observed_object = hosted_git_revision_id_valid(observed.as_bytes());
    if !observed_object {
        return false;
    }
    let requested_object = hosted_git_revision_id_valid(requested.as_bytes());
    let valid = !requested_object || requested == observed;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(hosted_resource_requested_base_rule(requested, observed, requested_object, valid));
    }
    valid
}

// Rule — A file mutation receipt echoes the original path and the destination when supplied.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures hosted_file_mutation_paths_rule(requested, observed, destination, valid)))]
pub fn hosted_file_mutation_paths_match(
    requested: &str,
    observed: &str,
    destination: Option<(&str, &str)>,
) -> bool {
    requested == observed
        && match destination {
            Some((expected, actual)) => expected == actual,
            None => true,
        }
}

// Rule — A file list echoes the requested directory and stays within the supplied limit.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures hosted_file_list_receipt_rule(directory, observed, count, limit, valid)))]
pub fn hosted_file_list_receipt_matches(directory: &str, observed: &str, count: usize, limit: usize) -> bool {
    directory == observed && count <= limit
}

// Rule — The returned path is the exact listed name under the original directory.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures hosted_file_list_entry_rule(directory@, name@, path@, valid)))]
pub fn hosted_file_list_entry_matches(directory: &[u8], name: &[u8], path: &[u8]) -> bool {
    if name.len() == 0
        || (name.len() == 1 && name[0] == b'.')
        || (name.len() == 2 && name[0] == b'.' && name[1] == b'.')
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= name.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] name@[i] != 47u8,
            name@.len() > 0,
            !(name@.len() == 1 && name@[0] == 46u8),
            !(name@.len() == 2 && name@[0] == 46u8 && name@[1] == 46u8),
        decreases name.len() - index,
    ))]
    while index < name.len() {
        if name[index] == b'/' {
            return false;
        }
        index += 1;
    }
    if directory.len() == 0 {
        return path.len() == name.len() && path.starts_with(name);
    }
    let prefix_len = directory.len();
    if path.len() <= prefix_len || !path.starts_with(directory) || path[prefix_len] != b'/' {
        return false;
    }
    let (_, entry_name) = path.split_at(prefix_len + 1);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(entry_name@ =~= path@.subrange(prefix_len as int + 1, path@.len() as int));
    }
    entry_name.len() == name.len() && entry_name.starts_with(name)
}

// Rule — The file write receipt reports the exact number of decoded request bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures hosted_file_write_size_rule(decoded, observed, valid)))]
pub fn hosted_file_write_size_matches(decoded: u64, observed: u64) -> bool {
    decoded == observed
}

// Rule — A receipt echoes the exact expected digest string.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures hosted_receipt_digest_rule(computed, observed, valid)))]
pub fn hosted_receipt_digest_matches(computed: &str, observed: &str) -> bool {
    computed == observed
}

// Rule — A Browser response must identify the same Agent and boot as the request.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures hosted_browser_receiver_rule(slot, boot, observed_slot, observed_boot, valid)))]
pub fn hosted_browser_receiver_matches(
    slot: &str, boot: &str, observed_slot: &str, observed_boot: &str,
) -> bool {
    slot == observed_slot && boot == observed_boot
}

// Rule — BrowserControl echoes an explicitly requested context and the optional operation.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures hosted_browser_control_refs_rule(context, observed_context, operation, observed_operation, valid)))]
pub fn hosted_browser_control_refs_match(
    context: Option<&str>, observed_context: &str,
    operation: Option<&str>, observed_operation: Option<&str>,
) -> bool {
    (match context {
        Some(expected) => expected == observed_context,
        None => true,
    }) && (match (operation, observed_operation) {
        (Some(expected), Some(observed)) => expected == observed,
        (None, None) => true,
        _ => false,
    })
}

// Rule — Only a frame-free Paused, NotEnabled or Unsupported observation can stand in for another context.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures hosted_browser_observation_context_rule(context, observed_context, state, has_frame, valid)))]
pub fn hosted_browser_observation_context_matches(
    context: Option<&str>, observed_context: Option<&str>, state: BrowserState, has_frame: bool,
) -> bool {
    let Some(expected) = context else {
        return true;
    };
    matches!(observed_context, Some(observed) if observed == expected)
        || (!has_frame && matches!(state, BrowserState::Paused | BrowserState::NotEnabled | BrowserState::Unsupported))
}

// Rule — A present stall reading is a fraction of 1,000; an absent reading is allowed.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures hosted_resource_stall_rule(stall, valid)))]
pub fn hosted_resource_stall_valid(stall: Option<u16>) -> bool {
    match stall {
        Some(permille) => permille <= 1_000,
        None => true,
    }
}

// Rule — Each distinct requested slot has one matching positional outcome.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures hosted_reopen_batch_rule(plans@, replies@, valid)))]
pub fn hosted_reopen_batch_matches(
    plans: &[(&str, &str)],
    replies: &[(&str, HostedReopenOutcome<'_>)],
) -> bool {
    if plans.len() != replies.len() {
        return false;
    }

    let mut seen = HashSet::<String>::new();
    let mut index = 0;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal(vstd::laws_eq::obeys_deep_eq);
        assert(vstd::laws_eq::obeys_deep_eq::<String>());
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= plans.len(), plans.len() == replies.len(),
            vstd::std_specs::hash::hash_set_inv(&seen),
            vstd::laws_eq::obeys_deep_eq::<String>(),
            forall|id: Seq<char>| #[trigger] seen.deep_view().contains(id)
                == hosted_reopen_slot_seen(plans@, index as int, id),
            hosted_reopen_slots_unique(plans@, index as int),
            forall|i: int| 0 <= i < index ==> hosted_reopen_batch_entry((#[trigger] plans@[i]), replies@[i]),
        decreases plans.len() - index,
    ))]
    while index < plans.len() {
        let (slot, conversation) = plans[index];
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost previous = seen.deep_view(); }
        let key = slot.to_owned();
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(key@ == slot@);
            assert(previous.contains(slot@) == hosted_reopen_slot_seen(plans@, index as int, slot@));
        }
        let fresh = seen.insert(key);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(fresh == !previous.contains(slot@));
            assert(seen.deep_view() =~= previous.insert(slot@));
        }
        if !fresh {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(hosted_reopen_slot_seen(plans@, index as int, slot@));
                let earlier = choose|i: int| 0 <= i < index && (#[trigger] plans@[i]).0@ == slot@;
                assert(plans@[earlier].0@ == plans@[index as int].0@);
            }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(!hosted_reopen_slot_seen(plans@, index as int, slot@));
            assert forall|id: Seq<char>| #[trigger] seen.deep_view().contains(id)
                == hosted_reopen_slot_seen(plans@, index as int + 1, id) by {
                if id == slot@ {
                    assert(plans@[index as int].0@ == id);
                } else if previous.contains(id) {
                    let earlier = choose|i: int| 0 <= i < index && (#[trigger] plans@[i]).0@ == id;
                    assert(plans@[earlier].0@ == id);
                } else if hosted_reopen_slot_seen(plans@, index as int + 1, id) {
                    let earlier = choose|i: int| 0 <= i <= index && (#[trigger] plans@[i]).0@ == id;
                    assert(earlier < index);
                    assert(hosted_reopen_slot_seen(plans@, index as int, id));
                }
            }
            assert forall|i: int, j: int| 0 <= i < j <= index implies
                (#[trigger] plans@[i]).0@ != (#[trigger] plans@[j]).0@ by {
                if j == index && plans@[i].0@ == slot@ {
                    assert(hosted_reopen_slot_seen(plans@, index as int, slot@));
                }
            }
        }
        let (observed, outcome) = replies[index];
        if slot != observed || !hosted_reopen_outcome_matches(Some(conversation), outcome) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — The prepared output belongs to the valid retained ACP session and a live stream ID.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures hosted_prepared_session_rule(requested, observed, stream, valid)))]
pub fn hosted_prepared_session_matches(requested: &str, observed: &str, stream: &[u8; 16]) -> bool {
    if requested != observed || crate::acp_session_validation::validate(observed).is_err() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= 16, requested@ == observed@,
            crate::acp_session_validation::acp_session_identity_rule(observed, Ok(())),
            forall|i: int| 0 <= i < index ==> (#[trigger] stream@[i]) == 0,
        decreases 16 - index,
    ))]
    while index < stream.len() {
        if stream[index] != 0 {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorkspaceReceiptView<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub resolved_commit: &'a [u8],
    pub source_commit: Option<&'a str>,
    pub absolute_path: bool,
}

/// Bind a returned Workspace to the complete request and both commit observations.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures hosted_workspace_receipt_admission_rule(id, name, source, receipt, valid)))]
pub fn hosted_workspace_receipt_admission(
    id: &str, name: &str, source: HostedWorkspaceSource<'_>, receipt: WorkspaceReceiptView<'_>,
) -> bool {
    hosted_transport_workspace_identity_matches(id, name, receipt.id, receipt.name)
        && receipt.absolute_path
        && hosted_git_revision_id_valid(receipt.resolved_commit)
        && hosted_transport_workspace_source_matches(source, receipt.source_commit)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum HostedResourceReceiptFacts<'a> {
    InspectShape,
    PathShape { worktree_absolute: bool, home_absolute: bool },
    LookupBranch(Option<&'a str>),
    InspectWorktreeSuffix(bool),
    InspectHomeSuffix(bool),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostedResourceReceiptPlan {
    Refuse,
    ReadShape,
    ReadBranch,
    ReadWorktreeSuffix,
    ReadHomeSuffix,
    Accept,
}

/// Request each subsequent observation only after the original preceding guard passes.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures hosted_resource_receipt_admission_rule(agent, observed, operation, base, observed_base, facts, plan)))]
pub fn hosted_resource_receipt_admission(
    agent: &str, observed: &str, operation: Option<&str>, base: &str, observed_base: &str,
    facts: HostedResourceReceiptFacts<'_>,
) -> HostedResourceReceiptPlan {
    use HostedResourceReceiptFacts::*;
    use HostedResourceReceiptPlan::*;
    if !hosted_resource_slot_matches(agent, observed) {
        return Refuse;
    }
    match facts {
        InspectShape => ReadShape,
        PathShape { worktree_absolute, home_absolute } => {
            if worktree_absolute && home_absolute { ReadBranch } else { Refuse }
        }
        LookupBranch(branch) => {
            if hosted_resource_operation_matches(operation, branch) && hosted_resource_base_matches(base, observed_base) {
                ReadWorktreeSuffix
            } else { Refuse }
        }
        InspectWorktreeSuffix(matches) => {
            if matches { ReadHomeSuffix } else { Refuse }
        }
        InspectHomeSuffix(matches) => {
            if matches { Accept } else { Refuse }
        }
    }
}

/// Accept the exact original install digest only with all completed command receipts.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures hosted_prepared_install_evidence_rule(computed, observed, receipts@, expected, valid)))]
pub fn hosted_prepared_install_evidence(computed: &str, observed: &str, receipts: &[CommandReceipt], expected: usize) -> bool {
    hosted_receipt_digest_matches(computed, observed) && hosted_command_receipts_match(receipts, expected)
}


// Rule — Admit a mutation only after correlating its authority and the original
// variant-specific evidence. The evidence reader stays lazy on authority failure.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    requires hosted_mutation_receipt_rule(expected_fence, expected_id, actual_fence, actual_id, true)
        ==> evidence.requires(()) && hosted_mutation_evidence_unique(evidence),
    ensures hosted_mutation_admission_rule(expected_fence, expected_id, actual_fence, actual_id, evidence, valid),
))]
pub fn hosted_mutation_admission(
    expected_fence: u64,
    expected_id: &str,
    actual_fence: u64,
    actual_id: &str,
    evidence: impl FnOnce() -> bool,
) -> bool {
    hosted_mutation_receipt_matches(expected_fence, expected_id, actual_fence, actual_id)
        && evidence()
}


#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostedMutationHomeFacts<'a> {
    BeforeHome,
    Home { configured: Option<&'a str>, fixture: Option<&'a str> },
    Receipt(bool),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostedMutationHomePlan<'a> {
    ReadHome,
    InspectReceipt(&'a str),
    MissingHome,
    Mismatch,
    Accepted,
}

// Rule — Check a Home only for the original resource-bearing operations.
// A configured Home has precedence over the fixture and the receipt must match.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures hosted_mutation_home_admission_rule(required, facts, plan)))]
pub fn hosted_mutation_home_admission(
    required: bool,
    facts: HostedMutationHomeFacts<'_>,
) -> HostedMutationHomePlan<'_> {
    use HostedMutationHomeFacts::*;
    use HostedMutationHomePlan::*;
    if !required {
        return Accepted;
    }
    match facts {
        BeforeHome => ReadHome,
        Home { configured: Some(home), .. } => InspectReceipt(home),
        Home { configured: None, fixture: Some(home) } => InspectReceipt(home),
        Home { configured: None, fixture: None } => MissingHome,
        Receipt(true) => Accepted,
        Receipt(false) => Mismatch,
    }
}


#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum HostedMutationEvidence {
    Bootstrap { workspace: bool, commands: bool },
    BootstrapPrepared(bool),
    InitializeWorkspace { workspace: bool, commands: bool },
    RemoveWorkspace(bool),
    OpenComplete { resources: bool, session: bool },
    PurgeSlot(bool),
    RestoreAndReopen(bool),
    PrepareResources { resources: bool, session: bool },
    Restart(bool),
    Stop(bool),
    InstallSkill(bool),
    RotateCredential(bool),
    Mismatched,
}

// Rule — Every matching mutation variant requires the complete receipt
// observations for its own operation. A mismatched pair always refuses.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures hosted_mutation_evidence_admission_rule(evidence, valid)))]
pub fn hosted_mutation_evidence_admission(evidence: HostedMutationEvidence) -> bool {
    use HostedMutationEvidence::*;
    match evidence {
        Bootstrap { workspace, commands } | InitializeWorkspace { workspace, commands } => workspace && commands,
        OpenComplete { resources, session } | PrepareResources { resources, session } => resources && session,
        BootstrapPrepared(valid) | RemoveWorkspace(valid) | PurgeSlot(valid) | RestoreAndReopen(valid)
        | Restart(valid) | Stop(valid) | InstallSkill(valid) | RotateCredential(valid) => valid,
        Mismatched => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum HostedReplyEvidence {
    BrowserControl { receiver: bool, references: bool, context_id: bool, control: bool },
    Browser { receiver: bool, observation: bool, context: bool },
    UploadAgentAttachment(bool),
    ListAgentFiles { header: bool, entries: bool },
    ReadAgentFile { receipt: bool, content: bool },
    WriteAgentFile { receipt: bool, digest_shape: bool, decoded: bool, size: bool, digest: bool },
    RenameAgentFile(bool),
    DeleteAgentFile(bool),
    CacheSkillArchive(bool),
    ToolProxyStatus(bool),
    RuntimeStatus(bool),
    PreparedAgentStatus(bool),
    Resources(bool),
    Failure(bool),
    Mismatched,
}

// Rule — A decoded reply requires every original observation for its matching
// request variant; failure receipts must match the original operation.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures hosted_reply_admission_rule(evidence, valid)))]
pub fn hosted_reply_admission(evidence: HostedReplyEvidence) -> bool {
    use HostedReplyEvidence::*;
    match evidence {
        BrowserControl { receiver, references, context_id, control } => receiver && references && context_id && control,
        Browser { receiver, observation, context } => receiver && observation && context,
        ListAgentFiles { header, entries } => header && entries,
        ReadAgentFile { receipt, content } => receipt && content,
        WriteAgentFile { receipt, digest_shape, decoded, size, digest } => receipt && digest_shape && decoded && size && digest,
        UploadAgentAttachment(valid) | RenameAgentFile(valid) | DeleteAgentFile(valid) | CacheSkillArchive(valid)
        | ToolProxyStatus(valid) | RuntimeStatus(valid) | PreparedAgentStatus(valid) | Resources(valid) | Failure(valid) => valid,
        Mismatched => false,
    }
}

// Rule — Check every actual list row against the original directory and its
// platform path validator. Stop reading at the first rejected row.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    requires hosted_file_entries_validator_defined(entries@, path_valid),
    ensures hosted_file_entries_admission_rule(directory, entries@, path_valid, valid),
))]
pub fn hosted_file_entries_admission(
    directory: &str, entries: &[(&str, &str)], path_valid: impl Fn(&str) -> bool,
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= entries.len(), hosted_file_entries_validator_defined(entries@, path_valid),
            forall|i: int| 0 <= i < index ==> #[trigger] hosted_file_entry_accepted(directory, entries@[i], path_valid),
        decreases entries.len() - index,
    ))]
    while index < entries.len() {
        let (name, path) = entries[index];
        let platform_path = path_valid(path);
        if !platform_path || !hosted_file_list_entry_matches(directory.as_bytes(), name.as_bytes(), path.as_bytes()) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!hosted_file_entry_accepted(directory, entries@[index as int], path_valid));
                assert(!(forall|i: int| 0 <= i < entries.len()
                    ==> #[trigger] hosted_file_entry_accepted(directory, entries@[i], path_valid)));
            }
            return false;
        }
        index += 1;
    }
    true
}

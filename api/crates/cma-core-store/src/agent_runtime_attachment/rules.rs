//! Decide whether a stored runtime attachment is well formed and belongs to its Agent, its startup and its Sandbox.
use cma_sandbox_domain::{ownership::OwnershipError, status::AgentStatus};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The stored numbers of an attachment. A missing number or one of another type is none.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct AttachmentNumbers {
    pub version: Option<i64>,
    pub provision_generation: Option<i64>,
    pub authority_fence: Option<i64>,
    pub conversation_generation: Option<i64>,
}

/// The stored stream field by its type.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoredStream<'a> {
    Null,
    Text(&'a str),
    Other,
}

/// The runtime that a Sandbox is bound to.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct BoundRuntime<'a> {
    pub runtime: &'a str,
    pub provision: Option<u64>,
    pub boot: Option<&'a str>,
}

/// The runtime that an attachment names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct AttachedRuntime<'a> {
    pub runtime: &'a str,
    pub provision: u64,
    pub boot: &'a str,
}

/// The identity of an Agent under startup and of what it was created with.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StartupAgent<'a> {
    pub agent: &'a str,
    pub owner: &'a str,
    pub created_at: &'a str,
    pub fingerprint: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
    pub sandbox: &'a str,
}

/// One opened conversation, as the attachment or the startup proof names it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct OpenedConversation<'a> {
    pub agent: &'a str,
    pub operation: &'a str,
    pub fence: u64,
    pub conversation: &'a str,
    pub generation: u64,
}

/// What a finished startup leaves in the lease and in the settled operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct SettledStartup<'a> {
    pub lease_fence: Option<u64>,
    pub lease_has_operation: bool,
    pub settled_fence: Option<u64>,
    pub settled_operation: Option<&'a str>,
}

/// The names in the receipt of a ready startup.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StartupReceipt<'a> {
    pub operation: Option<&'a str>,
    pub member: Option<&'a str>,
    pub epoch: Option<u64>,
    pub fence: Option<u64>,
    pub created_at: Option<&'a str>,
    pub request: Option<&'a str>,
}

/// The names that the receipt must have.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ClaimedStartup<'a> {
    pub operation: &'a str,
    pub member: &'a str,
    pub epoch: u64,
    pub fence: u64,
    pub created_at: &'a str,
    pub request: &'a str,
}

/// Where an open request was sent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct OpenTarget<'a> {
    pub fence: u64,
    pub sandbox: &'a str,
    pub generation: u64,
    pub boot: &'a str,
    pub home: &'a str,
    pub workspace: Option<&'a str>,
}

/// Whether each value that the receipt repeats is the one of the claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RepeatedValues {
    pub worktree: bool,
    pub first_command: bool,
    pub first_command_hold: bool,
    pub proof: bool,
}

/// The parents of a worktree.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct WorktreeParents<'a> {
    pub sandbox: &'a str,
    pub workspace: &'a str,
    pub agent: Option<&'a str>,
}

// Rule — An attachment has version 1, and its two generations and its fence are positive.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_numbers_rule(*numbers, result)))]
pub fn numbers_accepted(numbers: &AttachmentNumbers) -> bool {
    matches!(numbers.version, Some(1))
        && matches!(numbers.provision_generation, Some(number) if number > 0)
        && matches!(numbers.authority_fence, Some(number) if number > 0)
        && matches!(numbers.conversation_generation, Some(number) if number > 0)
}

// Rule — An attached name has 1 to 512 bytes, no white space at its ends and no control character.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_name_rule(bytes, trimmed, control, result)))]
pub fn name_accepted(bytes: usize, trimmed: bool, control: bool) -> bool {
    bytes > 0 && bytes <= 512 && trimmed && !control
}

// Rule — An attachment is readable only with an accepted name of its runtime and of its conversation, a boot ID of 32 digits and an operation of 64.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_texts_rule(runtime, conversation, boot@, operation@, result)))]
pub fn texts_accepted(runtime: bool, conversation: bool, boot: &[u8], operation: &[u8]) -> bool {
    runtime && conversation && hex_accepted(boot, 32) && hex_accepted(operation, 64)
}

// Rule — An attached key has exactly the given number of lower hexadecimal digits.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_hex_rule(bytes@, length, result)))]
pub fn hex_accepted(bytes: &[u8], length: usize) -> bool {
    if bytes.len() != length {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(), bytes.len() == length,
            forall |i: int| 0 <= i < index ==> attachment_hex_digit(#[trigger] bytes@[i]),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !matches!(byte, b'0'..=b'9' | b'a'..=b'f') {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A stored stream is null or a text. Any other type and a missing field are refused.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_stream_field_rule(field, result)))]
pub fn stream_field(field: StoredStream<'_>) -> Result<Option<&str>, ()> {
    match field {
        StoredStream::Null => Ok(None),
        StoredStream::Text(text) => Ok(Some(text)),
        StoredStream::Other => Err(()),
    }
}

// Rule — A stream identity is not the nil one and is stored in its canonical text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_stream_rule(id, canonical, result)))]
pub fn stream_accepted(id: u128, canonical: bool) -> bool {
    id != 0 && canonical
}

// Rule — A stored generation or fence is a number that is not negative.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_generation_rule(stored, result)))]
pub fn stored_generation(stored: Option<i64>) -> Option<u64> {
    match stored {
        Some(number) if number >= 0 => Some(number as u64),
        _ => None,
    }
}

// Rule — An attachment belongs to a Sandbox that is bound to the same runtime, provisioning and boot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_runtime_rule(bound, *attached, result)))]
pub fn runtime_attached(bound: Option<BoundRuntime<'_>>, attached: &AttachedRuntime<'_>) -> bool {
    match bound {
        Some(bound) => {
            bound.runtime == attached.runtime
                && matches!(bound.provision, Some(provision) if provision == attached.provision)
                && match bound.boot {
                    Some(boot) => boot == attached.boot,
                    None => false,
                }
        }
        None => false,
    }
}

// Rule — Only a ready, working or waiting Agent of this owner has an attached runtime, and only while it is neither stopping nor deleted.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_agent_rule(status, stopping, deleted, agent, owned, result)))]
pub fn agent_attached(
    status: AgentStatus,
    stopping: bool,
    deleted: bool,
    agent: &str,
    owned: &str,
) -> bool {
    matches!(
        status,
        AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval
    ) && !stopping
        && !deleted
        && agent == owned
}

// Rule — An attachment serves the conversation that the Agent has now, under the same generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_conversation_rule(stored, generation, attached, attached_generation, result)))]
pub fn conversation_attached(
    stored: Option<&str>,
    generation: Option<u64>,
    attached: &str,
    attached_generation: u64,
) -> bool {
    match (stored, generation) {
        (Some(stored), Some(generation)) => stored == attached && generation == attached_generation,
        _ => false,
    }
}

// Rule — A startup claim and the stored Agent name the same Agent, owner, creation and parents.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_startup_agent_rule(*stored, *claimed, result)))]
pub fn startup_agent(stored: &StartupAgent<'_>, claimed: &StartupAgent<'_>) -> bool {
    stored.agent == claimed.agent
        && stored.owner == claimed.owner
        && stored.created_at == claimed.created_at
        && stored.fingerprint == claimed.fingerprint
        && stored.workspace == claimed.workspace
        && stored.worktree == claimed.worktree
        && stored.sandbox == claimed.sandbox
}

// Rule — A startup claim belongs to the receiver that owns the Agent, by epoch and member.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_receiver_rule(epoch, member, owner_epoch, owner, result)))]
pub fn startup_receiver(epoch: Option<u64>, member: &str, owner_epoch: u64, owner: &str) -> bool {
    matches!(epoch, Some(epoch) if epoch == owner_epoch) && member == owner
}

// Rule — The attachment and the startup proof name the same open of the same Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_opened_rule(*attached, *proved, result)))]
pub fn startup_opened(attached: &OpenedConversation<'_>, proved: &OpenedConversation<'_>) -> bool {
    attached.agent == proved.agent
        && attached.operation == proved.operation
        && attached.fence == proved.fence
        && attached.conversation == proved.conversation
        && attached.generation == proved.generation
}

/// The receiver that a startup names beside the one that owns the Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StartupOwner<'a> {
    pub epoch: Option<u64>,
    pub member: &'a str,
    pub owner_epoch: u64,
    pub owner: &'a str,
}

// Rule — A startup is the one of this attachment only for the same Agent, its present owner, the same open and the runtime of its Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_startup_rule(stored, claimed, receiver, attached, proved, running, result)))]
pub fn startup_attached(
    stored: &StartupAgent<'_>,
    claimed: &StartupAgent<'_>,
    receiver: &StartupOwner<'_>,
    attached: &OpenedConversation<'_>,
    proved: &OpenedConversation<'_>,
    running: bool,
) -> bool {
    startup_agent(stored, claimed)
        && startup_receiver(
            receiver.epoch,
            receiver.member,
            receiver.owner_epoch,
            receiver.owner,
        )
        && startup_opened(attached, proved)
        && running
}

// Rule — A startup is settled when the released lease and the settled operation keep its fence, and only the settled operation names it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_settled_rule(*stored, fence, operation, result)))]
pub fn startup_settled(stored: &SettledStartup<'_>, fence: u64, operation: &str) -> bool {
    matches!(stored.lease_fence, Some(kept) if kept == fence)
        && !stored.lease_has_operation
        && matches!(stored.settled_fence, Some(kept) if kept == fence)
        && match stored.settled_operation {
            Some(settled) => settled == operation,
            None => false,
        }
}

// Rule — The receipt of a startup names the operation, member, epoch, fence, creation and request of its claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_receipt_rule(*stored, *claimed, result)))]
pub fn receipt_matches(stored: &StartupReceipt<'_>, claimed: &ClaimedStartup<'_>) -> bool {
    match (
        stored.operation,
        stored.member,
        stored.created_at,
        stored.request,
    ) {
        (Some(operation), Some(member), Some(created_at), Some(request)) => {
            operation == claimed.operation
                && member == claimed.member
                && created_at == claimed.created_at
                && request == claimed.request
                && matches!(stored.epoch, Some(epoch) if epoch == claimed.epoch)
                && matches!(stored.fence, Some(fence) if fence == claimed.fence)
        }
        _ => false,
    }
}

// Rule — The open of a startup was sent to the attached runtime, home and Workspace. An open without a Workspace is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_target_rule(*sent, *expected, result)))]
pub fn target_matches(sent: &OpenTarget<'_>, expected: &OpenTarget<'_>) -> bool {
    sent.fence == expected.fence
        && sent.sandbox == expected.sandbox
        && sent.generation == expected.generation
        && sent.boot == expected.boot
        && sent.home == expected.home
        && match (sent.workspace, expected.workspace) {
            (Some(sent), Some(expected)) => sent == expected,
            _ => false,
        }
}

// Rule — A startup is proved when its receipt, its open target and every repeated value agree with the claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_proved_rule(receipt, target, repeated, result)))]
pub fn startup_proved(receipt: bool, target: bool, repeated: RepeatedValues) -> bool {
    receipt
        && target
        && repeated.worktree
        && repeated.first_command
        && repeated.first_command_hold
        && repeated.proof
}

// Rule — An attached Agent works in a ready Workspace of its Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_workspace_rule(ready, stored, sandbox, result)))]
pub fn workspace_attached(ready: bool, stored: &str, sandbox: &str) -> bool {
    ready && stored == sandbox
}

// Rule — An attached Agent works in its own ready worktree of the same Sandbox and Workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_worktree_rule(ready, *stored, *expected, result)))]
pub fn worktree_attached(
    ready: bool,
    stored: &WorktreeParents<'_>,
    expected: &WorktreeParents<'_>,
) -> bool {
    ready
        && stored.sandbox == expected.sandbox
        && stored.workspace == expected.workspace
        && match (stored.agent, expected.agent) {
            (Some(stored), Some(expected)) => stored == expected,
            _ => false,
        }
}

// Rule — The worktree keeps the path, the branch and the base commit that its startup proved.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_tree_rule(stored, proved, result)))]
pub fn tree_proved(stored: (&str, &str, &str), proved: (&str, &str, &str)) -> bool {
    stored.0 == proved.0 && stored.1 == proved.1 && stored.2 == proved.2
}

// Rule — A checkpoint gives the stream of an attachment only for this Agent and generation. After a reopen of the Sandbox its generation is at least the provisioning.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_output_rule(same_agent, checkpoint, generation, reopened, provision, result)))]
pub fn output_attached(
    same_agent: bool,
    checkpoint: u64,
    generation: u64,
    reopened: bool,
    provision: u64,
) -> bool {
    same_agent && checkpoint == generation && (!reopened || checkpoint >= provision)
}

// Rule — A stream that the attachment already names cannot be replaced by another one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_pinned_rule(pinned, observed, result)))]
pub fn stream_kept(pinned: Option<u128>, observed: u128) -> bool {
    match pinned {
        Some(pinned) => pinned == observed,
        None => true,
    }
}

// Rule — An attachment needs an active Sandbox that is bound to its runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_sandbox_rule(active, runtime, result)))]
pub fn sandbox_attached(active: bool, runtime: bool) -> bool {
    active && runtime
}

// Rule — An owner is current only when the check says so. A stale owner and a missing ownership store give no witness, and every other failure stays an error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_owner_rule(check, result)))]
pub fn owner_current(check: Option<Result<(), OwnershipError>>) -> Result<bool, OwnershipError> {
    match check {
        None | Some(Err(OwnershipError::Stale)) => Ok(false),
        Some(Ok(())) => Ok(true),
        Some(Err(error)) => Err(error),
    }
}

// Rule — A startup without a first command needs no release. A startup with one needs the proof that it released it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_release_rule(released, result)))]
pub fn first_command_settled(released: Option<bool>) -> bool {
    match released {
        Some(released) => released,
        None => true,
    }
}

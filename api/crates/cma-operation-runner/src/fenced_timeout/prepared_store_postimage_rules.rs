//! Preserve the original Prepared child authority when publishing Ready.

use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepared_store_postimage_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct PreparedChildFence {
    pub receiver: u64,
    pub next: u64,
}

/// The receiver inherits the stronger fence and future work starts above it.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures prepared_child_fence_result(lease, accepted, next, plan),
))]
pub fn prepared_child_fence(lease: u64, accepted: u64, next: u64) -> Option<PreparedChildFence> {
    let receiver = if lease > accepted { lease } else { accepted };
    if receiver >= i64::MAX as u64 {
        return None;
    }
    let successor = receiver + 1;
    Some(PreparedChildFence {
        receiver,
        next: if next > successor { next } else { successor },
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct PreparedReadySequence {
    pub opened: u64,
    pub ready: u64,
}

/// Append ConversationOpened followed by Ready on the same admitted stream.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures prepared_ready_sequence_result(last, plan),
))]
pub fn prepared_ready_sequence(last: u64) -> Option<PreparedReadySequence> {
    let opened = last.checked_add(1)?;
    let ready = opened.checked_add(1)?;
    Some(PreparedReadySequence { opened, ready })
}

/// A Workspace and its Worktree keep the admitted predecessor operation.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures prepared_workspace_authority_result(operation, expected, kind, fence, origin, predecessor, phase, matches),
))]
pub fn prepared_workspace_authority(
    operation: &str,
    expected: &str,
    kind: MajorOpKind,
    fence: u64,
    origin: u64,
    predecessor: u64,
    phase: OpExecPhase,
) -> bool {
    operation == expected
        && matches!(kind, MajorOpKind::CreateWorkspace)
        && fence == predecessor
        && origin == predecessor
        && matches!(phase, OpExecPhase::Executing)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PreparedStartupSource<M> {
    Publication(Option<M>),
    Rollback,
}

/// Forward publication also checks the admitted first message. Both routes
/// require the pending flag and retain the exact held command witness.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures prepared_startup_receipt_result(source, pending, receipt, result),
))]
pub fn prepared_startup_receipt<M, R>(
    source: PreparedStartupSource<M>,
    pending: bool,
    receipt: Option<R>,
) -> Option<Option<R>> {
    if matches!(source, PreparedStartupSource::Publication(message) if message.is_some() != pending)
        || receipt.is_some() != pending
    {
        None
    } else {
        Some(receipt)
    }
}

/// Identity from the three original Store child rows.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparedChildRows<'a> {
    pub workspace_id: &'a str,
    pub workspace_owner: &'a str,
    pub workspace_sandbox: &'a str,
    pub worktree_id: &'a str,
    pub worktree_owner: &'a str,
    pub worktree_sandbox: &'a str,
    pub worktree_workspace: &'a str,
    pub worktree_agent: Option<&'a str>,
    pub agent_id: &'a str,
    pub agent_owner: &'a str,
    pub agent_sandbox: &'a str,
    pub agent_workspace: &'a str,
    pub agent_worktree: &'a str,
}

/// The owned children must form the same Sandbox → Workspace → Agent/Worktree graph.
#[cfg_attr(verus_keep_ghost, verus_spec(equal =>
    ensures prepared_child_graph_result(owner, sandbox, rows, equal),
))]
pub fn prepared_child_graph_matches(
    owner: &str,
    sandbox: &str,
    rows: PreparedChildRows<'_>,
) -> bool {
    rows.workspace_owner == owner
        && rows.worktree_owner == owner
        && rows.agent_owner == owner
        && rows.workspace_sandbox == sandbox
        && rows.worktree_sandbox == sandbox
        && rows.agent_sandbox == sandbox
        && rows.worktree_workspace == rows.workspace_id
        && rows.agent_workspace == rows.workspace_id
        && rows.agent_worktree == rows.worktree_id
        && matches!(rows.worktree_agent, Some(recorded) if recorded == rows.agent_id)
}

/// Compare the provider's accepted resources to the children actually read.
/// The Worker has a separate request-to-response receipt gate.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparedChildResources<'a> {
    pub agent: &'a str,
    pub conversation: Option<&'a str>,
    pub reservation_conversation: Option<&'a str>,
    pub workspace_commit: Option<&'a str>,
    pub tree_commit: &'a str,
    pub tree_path: &'a str,
    pub branch: &'a str,
    pub home: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparedChildProvider<'a> {
    pub agent: &'a str,
    pub conversation: &'a str,
    pub commit: &'a str,
    pub path: &'a str,
    pub branch: &'a str,
    pub home: &'a str,
    pub stream: u128,
}

#[cfg_attr(verus_keep_ghost, verus_spec(equal =>
    ensures prepared_child_resources_result(rows, provider, equal),
))]
pub fn prepared_child_resources_match(
    rows: PreparedChildResources<'_>,
    provider: PreparedChildProvider<'_>,
) -> bool {
    matches!(rows.conversation, Some(held) if held == provider.conversation)
        && matches!(rows.reservation_conversation, Some(held) if held == provider.conversation)
        && matches!(rows.workspace_commit, Some(held) if held == provider.commit)
        && rows.tree_path == provider.path
        && rows.branch == provider.branch
        && rows.tree_commit == provider.commit
        && rows.agent == provider.agent
        && rows.home == provider.home
        && provider.stream != 0
}

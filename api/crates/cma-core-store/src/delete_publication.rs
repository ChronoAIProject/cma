//! Stored predecessor and provider finality qualification for Agent Delete.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("delete_publication_spec.rs");

pub mod checkout;
pub mod offline_path;
pub mod removed_checkout;
pub mod terminal;
pub mod terminal_receipt;

/// Qualify the stored Agent predecessor before choosing a Delete finality source.
#[cfg_attr(verus_keep_ghost, verus_spec(qualified => ensures delete_predecessor_result(revision, expected_revision, status, has_turn, has_stop, agent, worktree_agent, qualified)))]
pub fn delete_predecessor_matches(
    revision: u64,
    expected_revision: u64,
    status: &str,
    has_turn: bool,
    has_stop: bool,
    agent: &str,
    worktree_agent: Option<&str>,
) -> bool {
    revision == expected_revision
        && status == "deleting"
        && !has_turn
        && !has_stop
        && matches!(worktree_agent, Some(bound) if bound == agent)
}

/// Workspace and Worktree names in the runtime operation's target.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PurgeCheckout<'a> {
    pub workspace: &'a str,
    pub worktree: &'a str,
}

/// Current Sandbox, workspace, slot and lease from the settlement snapshot.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PurgeAuthority<'a> {
    pub sandbox_status: &'a str,
    pub sandbox: &'a str,
    pub generation: Option<u64>,
    pub boot: Option<&'a str>,
    pub home: Option<&'a str>,
    pub workspace: &'a str,
    pub checkout: PurgeCheckout<'a>,
    pub agent: &'a str,
    pub origin_fence: u64,
    pub write_fence: u64,
    pub operation: &'a str,
}

/// Scope and retained runtime reported by the original purge request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PurgeProvenance<'a> {
    pub origin_fence: u64,
    pub workspace: Option<&'a str>,
    pub sandbox: &'a str,
    pub generation: u64,
    pub boot: &'a str,
    pub home: &'a str,
}

/// Runtime operation and target carried by the purge request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PurgeRequest<'a> {
    pub fence: u64,
    pub operation: &'a str,
    pub slot: &'a str,
    pub checkout: Option<PurgeCheckout<'a>>,
    pub provenance: Option<PurgeProvenance<'a>>,
}

/// The runtime's acknowledged operation, slot and authority fence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PurgeReceipt<'a> {
    pub fence: u64,
    pub operation: &'a str,
    pub slot: &'a str,
}

/// Admit a purge receipt only for the exact operation and retained runtime in the snapshot.
#[cfg_attr(verus_keep_ghost, verus_spec(qualified => ensures delete_purge_result(authority, request, receipt, qualified)))]
pub fn delete_purge_matches(
    authority: PurgeAuthority<'_>,
    request: PurgeRequest<'_>,
    receipt: PurgeReceipt<'_>,
) -> bool {
    let Some(provenance) = request.provenance else {
        return false;
    };
    authority.sandbox_status == "active"
        && request.fence == authority.write_fence
        && receipt.fence == authority.write_fence
        && request.operation == authority.operation
        && receipt.operation == request.operation
        && request.slot == authority.agent
        && receipt.slot == request.slot
        && matches!(request.checkout, Some(checkout)
            if checkout.workspace == authority.checkout.workspace
                && checkout.worktree == authority.checkout.worktree)
        && provenance.origin_fence == authority.origin_fence
        && matches!(provenance.workspace, Some(workspace) if workspace == authority.workspace)
        && provenance.sandbox == authority.sandbox
        && authority.generation == Some(provenance.generation)
        && matches!(authority.boot, Some(boot) if boot == provenance.boot)
        && matches!(authority.home, Some(home) if home == provenance.home)
}

pub mod terminal;

pub mod terminal_receipt;

pub mod receipt_route;

pub mod claim_terminal;

//! Decide whether a removed checkout is the one that the first startup of its Agent opened.

use cma_sandbox_domain::status::WorktreeStatus;

use crate::delete_publication::checkout::{same_checkout_identity, CheckoutIdentity};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("removed_checkout_spec.rs");

/// The removed checkout and its Agent as they are stored now, with the identity of the first startup.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RemovedCheckout<'a> {
    pub agent: &'a str,
    pub created_at: &'a str,
    pub operation: &'a str,
    pub key: &'a str,
    pub original_branch: &'a str,
    pub opened_branch: &'a str,
    pub branch: &'a str,
    pub base_commit: &'a str,
    pub identity: CheckoutIdentity<'a>,
}

/// What the stored receipt of the startup names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StartupReceipt<'a> {
    pub operation: &'a str,
    pub fence: Option<u64>,
    pub provenance_fence: u64,
    pub created_at: Option<&'a str>,
    pub request: Option<&'a str>,
    /// Whether the Open that the Agent keeps is the one of this receipt, if it keeps one.
    pub kept_open: Option<bool>,
}

/// What the runtime proved about the process that it opened.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OpenedProcess<'a> {
    pub agent: &'a str,
    pub key: &'a str,
    pub path: &'a str,
    pub branch: &'a str,
    pub base_commit: &'a str,
    pub request: &'a str,
    pub conversation: &'a str,
    pub generation: u64,
}

/// The first log entry of the startup, with its conversation and runtime if it opened one.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OpeningEntry<'a> {
    pub agent: &'a str,
    pub opened: Option<(&'a str, u64)>,
}

/// The checkout at one stage of the startup.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CheckoutStage<'a> {
    pub status: WorktreeStatus,
    pub branch: &'a str,
    pub base_commit: &'a str,
    pub identity: CheckoutIdentity<'a>,
}

// Rule — A checkout was removed after its own startup only when the receipt, the opened process, the first entry and both stages of the startup all name this Agent, this effect and this checkout.
#[cfg_attr(verus_keep_ghost, verus_spec(proved =>
    ensures removed_checkout_opened_rule(now, receipt, process, entry, creating, ready, proved)))]
pub fn removed_checkout_opened(
    now: &RemovedCheckout<'_>,
    receipt: &StartupReceipt<'_>,
    process: &OpenedProcess<'_>,
    entry: &OpeningEntry<'_>,
    creating: &CheckoutStage<'_>,
    ready: &CheckoutStage<'_>,
) -> bool {
    let received = receipt.operation == now.operation
        && matches!(receipt.fence, Some(fence) if fence == receipt.provenance_fence)
        && matches!(receipt.created_at, Some(created) if created == now.created_at)
        && matches!(receipt.request, Some(request) if request == process.request)
        && !matches!(receipt.kept_open, Some(false));
    let opened = process.agent == now.agent
        && process.key == now.key
        && process.path == now.identity.path
        && process.branch == now.branch
        && process.base_commit == now.base_commit
        && entry.agent == now.agent
        && matches!(entry.opened, Some((conversation, generation))
            if conversation == process.conversation && generation == process.generation);
    let created = matches!(creating.status, WorktreeStatus::Creating)
        && creating.branch == now.original_branch
        && (creating.base_commit.is_empty() || creating.base_commit == now.base_commit)
        && same_checkout_identity(creating.identity, now.identity);
    let published = now.branch == now.opened_branch
        && matches!(ready.status, WorktreeStatus::Ready)
        && ready.branch == now.branch
        && ready.base_commit == now.base_commit
        && same_checkout_identity(ready.identity, now.identity);
    received && opened && created && published
}

/// The original startup provenance from the retained Worktree's Open.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RemovedCheckoutProvenance<'a> {
    pub origin_fence: u64,
    pub sandbox: &'a str,
    pub generation: u64,
    pub boot: &'a str,
    pub home: &'a str,
    pub workspace: Option<&'a str>,
}

/// Rule — The retained Open must identify the first startup and the exact
/// Sandbox, Workspace and Home with a recorded runtime generation and boot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    removed_checkout_provenance_result(observed, sandbox, workspace, home, result),
))]
pub fn removed_checkout_provenance_matches(
    observed: RemovedCheckoutProvenance<'_>,
    sandbox: &str,
    workspace: &str,
    home: &str,
) -> bool {
    observed.origin_fence == 1
        && observed.sandbox == sandbox
        && observed.generation > 0
        && !observed.boot.is_empty()
        && observed.home == home
        && matches!(observed.workspace, Some(retained) if retained == workspace)
}

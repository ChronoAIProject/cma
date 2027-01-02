//! Original Open evidence used by offline Workspace removal.

use cma_runtime_wire::runtime_ledger_maintenance::valid_sha256;
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::{SandboxStatus, WorktreeStatus},
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("original_open_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OfflineWorkspace<'a> {
    pub id: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub created_at: &'a str,
    pub name: &'a str,
    pub path: &'a str,
    pub commit: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OfflineTree<'a> {
    pub id: &'a str,
    pub agent: Option<&'a str>,
    pub workspace: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub name: &'a str,
    pub path: &'a str,
    pub base: &'a str,
    pub status: WorktreeStatus,
    pub branch: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OfflineAgent<'a> {
    pub id: &'a str,
    pub workspace: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub tree: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OfflineParent<'a> {
    pub id: &'a str,
    pub owner: &'a str,
    pub status: SandboxStatus,
    pub runtime: bool,
}

/// Rule — Qualify the exact locked checkout associations before reading any Open evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures offline_open_scope_result(
    sandbox, current, workspace, agent, tree, exact_agent, exact_tree, path, allowed,
)))]
pub fn offline_open_scope(
    sandbox: OfflineParent<'_>,
    current: OfflineWorkspace<'_>,
    workspace: OfflineWorkspace<'_>,
    agent: OfflineAgent<'_>,
    tree: OfflineTree<'_>,
    exact_agent: bool,
    exact_tree: bool,
    path: bool,
) -> bool {
    exact_agent
        && exact_tree
        && sandbox.id == agent.sandbox
        && sandbox.owner == agent.owner
        && matches!(sandbox.status, SandboxStatus::Paused)
        && !sandbox.runtime
        && workspace.id == agent.workspace
        && workspace.sandbox == sandbox.id
        && workspace.owner == agent.owner
        && current.id == workspace.id
        && current.sandbox == workspace.sandbox
        && current.owner == workspace.owner
        && current.created_at == workspace.created_at
        && current.name == workspace.name
        && current.path == workspace.path
        && offline_optional_text(current.commit, workspace.commit)
        && tree.id == agent.tree
        && matches!(tree.agent, Some(owner) if owner == agent.id)
        && tree.workspace == workspace.id
        && tree.sandbox == sandbox.id
        && tree.owner == agent.owner
        && path
}

/// Rule — Match option presence and exact text.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures offline_optional_text_result(a, b, same)))]
pub fn offline_optional_text(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StartupLease<'a> {
    pub id: &'a str,
    pub kind: MajorOpKind,
    pub fence: u64,
    pub origin: u64,
    pub owner: &'a str,
    pub phase: OpExecPhase,
}

/// Rule — Use the publication lease before any current lease, rejecting an invalid selected origin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures offline_startup_lease_result(published, current, result)))]
pub fn offline_startup_lease<'a>(
    published: Option<StartupLease<'a>>,
    current: Option<StartupLease<'a>>,
) -> Result<Option<StartupLease<'a>>, ()> {
    let selected = if published.is_some() {
        published
    } else {
        current
    };
    if let Some(lease) = selected {
        if !matches!(lease.kind, MajorOpKind::StartAgent)
            || lease.id.is_empty()
            || lease.origin == 0
            || lease.origin > lease.fence
        {
            return Err(());
        }
    }
    Ok(selected)
}

/// Rule — The original reservation is still unclaimed only under the original StartAgent authority.
#[cfg_attr(verus_keep_ghost, verus_spec(unclaimed => ensures offline_startup_unclaimed_result(lease, expected_owner, unclaimed)))]
pub fn offline_startup_unclaimed(lease: StartupLease<'_>, expected_owner: &str) -> bool {
    matches!(lease.kind, MajorOpKind::StartAgent)
        && !lease.id.is_empty()
        && lease.owner == expected_owner
        && lease.fence == 1
        && lease.origin == 1
        && matches!(lease.phase, OpExecPhase::Executing)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OfflineStartupJournal {
    pub receiver: bool,
    pub first_release: bool,
    pub first_interruption: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OfflineStartup {
    pub pin: bool,
    pub publication: bool,
    pub journal: OfflineStartupJournal,
    pub lease_unclaimed: Option<bool>,
}

/// Rule — A removed checkout with no runtime effects or dispatched work can have no removal key.
#[cfg_attr(verus_keep_ghost, verus_spec(absent => ensures offline_open_pristine_result(
    status, no_effects, never_dispatched, branch, unmaterialized, startup, absent,
)))]
pub fn offline_open_pristine(
    status: WorktreeStatus,
    no_effects: bool,
    never_dispatched: bool,
    branch: &str,
    unmaterialized: &str,
    startup: Option<OfflineStartup>,
) -> bool {
    if !matches!(status, WorktreeStatus::Removed)
        || !no_effects
        || !never_dispatched
        || branch != unmaterialized
    {
        return false;
    }
    match startup {
        None => true,
        Some(startup) => {
            !startup.pin
                && !startup.publication
                && !startup.journal.receiver
                && !startup.journal.first_release
                && !startup.journal.first_interruption
                && !matches!(startup.lease_unclaimed, Some(false))
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OfflineDispatch {
    pub original_open: bool,
    pub work_lease: bool,
    pub work_receipts: bool,
    pub cleanup_debt: bool,
    pub cleanup_hold: bool,
    pub restart_order: bool,
    pub skills: bool,
    pub warm_conversation: bool,
    pub live_skills: bool,
    pub recovered_trees: bool,
    pub ready: bool,
    pub conversation: bool,
    pub generation: bool,
    pub active_turn: bool,
    pub operation: bool,
    pub queued: bool,
}

/// Rule — Absence of dispatch requires every retained work and conversation field to be empty.
#[cfg_attr(verus_keep_ghost, verus_spec(absent => ensures offline_no_dispatch_result(observed, absent)))]
pub fn offline_no_dispatch(observed: OfflineDispatch) -> bool {
    !observed.original_open
        && !observed.work_lease
        && !observed.work_receipts
        && !observed.cleanup_debt
        && !observed.cleanup_hold
        && !observed.restart_order
        && !observed.skills
        && !observed.warm_conversation
        && !observed.live_skills
        && !observed.recovered_trees
        && !observed.ready
        && !observed.conversation
        && !observed.generation
        && !observed.active_turn
        && !observed.operation
        && !observed.queued
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OpenPin<'a> {
    pub operation: &'a str,
    pub origin: u64,
    pub key: &'a str,
    pub digest: &'a str,
    pub sandbox: &'a str,
    pub home: &'a str,
    pub workspace: Option<&'a str>,
    pub tree: &'a str,
    pub path: &'a str,
    pub branch: &'a str,
    pub agent: &'a str,
    pub target_workspace: &'a str,
    pub target_tree: &'a str,
    pub base: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OpenKey<'a> {
    pub effect: &'a str,
    pub unmaterialized: &'a str,
    pub materialized: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OpenProof<'a> {
    pub key: &'a str,
    pub digest: &'a str,
    pub agent: &'a str,
    pub fence: u64,
    pub path: &'a str,
    pub branch: &'a str,
    pub base: &'a str,
}

/// Rule — Return only the original Open key tied to this checkout, retained Home and any lease or proof.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures offline_open_pin_result(
    pin, home, workspace, tree, expected, lease, proof, selected,
)))]
pub fn offline_open_pin<'a>(
    pin: OpenPin<'a>,
    home: &str,
    workspace: OfflineWorkspace<'_>,
    tree: OfflineTree<'_>,
    expected: OpenKey<'_>,
    lease: Option<StartupLease<'_>>,
    proof: Option<OpenProof<'_>>,
) -> Option<&'a str> {
    let branch_matches = match tree.status {
        WorktreeStatus::Creating | WorktreeStatus::Failed => tree.branch == expected.unmaterialized,
        WorktreeStatus::Ready => tree.branch == expected.materialized,
        WorktreeStatus::Removing | WorktreeStatus::Removed => {
            tree.branch == expected.materialized || tree.branch == expected.unmaterialized
        }
    };
    if pin.origin == 0
        || pin.operation.is_empty()
        || pin.key != expected.effect
        || pin.sandbox != tree.sandbox
        || pin.home != home
        || !matches!(pin.workspace, Some(id) if id == workspace.id)
        || pin.tree != tree.id
        || pin.path != tree.path
        || pin.branch != expected.unmaterialized
        || !branch_matches
        || !matches!(tree.agent, Some(id) if id == pin.agent)
        || pin.target_workspace != workspace.name
        || pin.target_tree != tree.name
        || pin.base.is_empty()
        || pin.base != tree.base
        || !matches!(workspace.commit, Some(commit) if commit == pin.base)
    {
        return None;
    }
    if let Some(lease) = lease {
        if pin.operation != lease.id || pin.origin != lease.origin {
            return None;
        }
    }
    if let Some(proof) = proof {
        if pin.key != proof.key || pin.digest != proof.digest {
            return None;
        }
    }
    Some(pin.key)
}

/// Rule — Read the retained conversation only after the original Open receipt key and digest match.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures offline_open_receipt_result(
    key, digest, received_key, received_digest, conversation, selected,
)))]
pub fn offline_open_receipt_conversation<'a>(
    key: &str,
    digest: &str,
    received_key: &str,
    received_digest: &str,
    conversation: Option<&'a str>,
) -> Option<&'a str> {
    if key == received_key && digest == received_digest {
        conversation
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StoredOpenReceipt<'a, R> {
    pub record: &'a R,
    pub key: &'a str,
    pub digest: &'a str,
}

/// Rule — After the pin is qualified, a stored receipt must match it before publication.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires offline_pinned_receipt_has_one_answer(pin_key, pin_digest, receipt, conversation, validate),
    ensures offline_pinned_receipt_result(pin_key, pin_digest, receipt, conversation, validate, result),
))]
pub fn offline_pinned_receipt<'a, R, F: FnOnce(&'a R, &'a str) -> bool>(
    pin_key: &str,
    pin_digest: &str,
    receipt: Option<StoredOpenReceipt<'a, R>>,
    conversation: Option<&'a str>,
    validate: F,
) -> Result<(), ()> {
    let Some(receipt) = receipt else {
        return Ok(());
    };
    let retained = offline_open_receipt_conversation(
        pin_key,
        pin_digest,
        receipt.key,
        receipt.digest,
        conversation,
    )
    .ok_or(())?;
    if !validate(receipt.record, retained) {
        return Err(());
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OfflineOpenRoute<'a> {
    Conflict,
    ReadPublication,
    Pinned(Option<&'a str>),
    CheckReservation,
}

/// Rule — A malformed pin refuses even with a publication. A valid publication outranks the pin.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures offline_open_route_result(
    pin, published, status, route,
)))]
pub fn offline_open_route<'a>(
    pin: Result<Option<&'a str>, ()>,
    published: bool,
    status: WorktreeStatus,
) -> OfflineOpenRoute<'a> {
    let Ok(pin) = pin else {
        return OfflineOpenRoute::Conflict;
    };
    if published {
        return OfflineOpenRoute::ReadPublication;
    }
    match pin {
        Some(_) if matches!(status, WorktreeStatus::Removed) => OfflineOpenRoute::Pinned(None),
        Some(key) => OfflineOpenRoute::Pinned(Some(key)),
        None => OfflineOpenRoute::CheckReservation,
    }
}

/// Rule — Inspect a published Open only with no live startup lease, the same Home and the recorded checkout base.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures offline_published_entry_result(
    current_lease, published_home, home, workspace, tree, ready, accepted,
)))]
pub fn offline_published_entry(
    current_lease: bool,
    published_home: &str,
    home: &str,
    workspace: OfflineWorkspace<'_>,
    tree: OfflineTree<'_>,
    ready: OfflineTree<'_>,
) -> bool {
    !current_lease
        && published_home == home
        && matches!(
            tree.status,
            WorktreeStatus::Ready | WorktreeStatus::Removing | WorktreeStatus::Removed
        )
        && !ready.base.is_empty()
        && matches!(workspace.commit, Some(commit) if commit == tree.base)
}

/// Rule — Check the complete checkout identity across a status or branch transition.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures offline_same_checkout_result(
    original, current, matches,
)))]
pub fn offline_same_checkout(original: OfflineTree<'_>, current: OfflineTree<'_>) -> bool {
    original.id == current.id
        && offline_optional_text(original.agent, current.agent)
        && original.workspace == current.workspace
        && original.sandbox == current.sandbox
        && original.owner == current.owner
        && original.name == current.name
        && original.path == current.path
        && original.base == current.base
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublishedOpenReceipt {
    ConstructionRefused,
    StoredAbsent,
    Exact,
    Mismatch,
}

/// Rule — Distinguish failed construction, absent receipt, exact receipt and drift.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires published_open_receipt_comparison_ready(constructed, stored, same),
    ensures published_open_receipt_result(constructed, stored, result),
))]
pub fn compare_published_open_receipt<'a, R, F: FnOnce(&'a R, &'a R) -> bool>(
    constructed: Option<&'a R>,
    stored: Option<&'a R>,
    same: F,
) -> PublishedOpenReceipt {
    let Some(receipt) = constructed else {
        return PublishedOpenReceipt::ConstructionRefused;
    };
    let Some(stored) = stored else {
        return PublishedOpenReceipt::StoredAbsent;
    };
    if same(stored, receipt) {
        PublishedOpenReceipt::Exact
    } else {
        PublishedOpenReceipt::Mismatch
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PublishedCheckout<'a, 'p> {
    pub source: OfflineTree<'a>,
    pub ready: OfflineTree<'a>,
    pub current: OfflineTree<'a>,
    pub proof: OpenProof<'p>,
    pub expected: OpenKey<'a>,
    pub agent: &'a str,
    pub fence: u64,
    pub receipt: PublishedOpenReceipt,
}

/// Rule — Published Open must bind the original source, Ready checkout, exact effect and retained receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(key => ensures offline_published_checkout_result(observed, key)))]
pub fn offline_published_checkout<'a, 'p>(
    observed: PublishedCheckout<'a, 'p>,
) -> Result<Option<&'p str>, ()> {
    let PublishedCheckout {
        source,
        ready,
        current,
        proof,
        expected,
        agent,
        fence,
        receipt,
    } = observed;
    if !matches!(
        receipt,
        PublishedOpenReceipt::StoredAbsent | PublishedOpenReceipt::Exact
    ) || !matches!(source.status, WorktreeStatus::Creating)
        || source.branch != expected.unmaterialized
        || !offline_same_checkout(source, current)
        || !matches!(ready.status, WorktreeStatus::Ready)
        || !offline_same_checkout(ready, current)
        || ready.branch != current.branch
        || proof.agent != agent
        || proof.fence != fence
        || proof.key != expected.effect
        || proof.path != current.path
        || proof.branch != current.branch
        || current.branch != expected.materialized
        || proof.base != current.base
    {
        return Err(());
    }
    if matches!(current.status, WorktreeStatus::Removed) {
        Ok(None)
    } else {
        Ok(Some(proof.key))
    }
}

/// Rule — An unpinned checkout is still reserved only with the original startup and no dispatch evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(reserved => ensures offline_open_reserved_result(
    workspace, tree, unmaterialized, journal, unclaimed, never_dispatched, reserved,
)))]
pub fn offline_open_reserved(
    workspace: OfflineWorkspace<'_>,
    tree: OfflineTree<'_>,
    unmaterialized: &str,
    journal: OfflineStartupJournal,
    unclaimed: bool,
    never_dispatched: bool,
) -> bool {
    matches!(tree.status, WorktreeStatus::Creating)
        && tree.branch == unmaterialized
        && (tree.base.is_empty() || matches!(workspace.commit, Some(commit) if commit == tree.base))
        && !journal.receiver
        && !journal.first_release
        && !journal.first_interruption
        && unclaimed
        && never_dispatched
}

/// Rule — Startup can create an original Open receipt only with a runtime generation and a proof fence at least the origin.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures original_open_receipt_start_result(
    authority, origin, generation, allowed,
)))]
pub fn original_open_receipt_start(authority: u64, origin: u64, generation: u64) -> bool {
    generation != 0 && authority >= origin
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct NumberedOpenReceipt<'a> {
    pub origin: u64,
    pub admitted_operation_nonblank: bool,
    pub conversation_nonblank: bool,
    pub conversation: &'a str,
    pub expected_effect: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum OriginalOpenIdentity<'a> {
    Numbered(NumberedOpenReceipt<'a>),
    Legacy(&'a str),
}

/// Rule — A receipt uses its admitted numbered effect and conversation, or its exact historical Agent key.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures original_open_receipt_identity_result(
    key, conversation, binding, accepted,
)))]
pub fn original_open_receipt_identity(
    key: &str,
    conversation: &str,
    binding: OriginalOpenIdentity<'_>,
) -> bool {
    match binding {
        OriginalOpenIdentity::Numbered(row) => {
            row.origin > 0
                && row.admitted_operation_nonblank
                && row.conversation_nonblank
                && row.conversation == conversation
                && row.expected_effect == key
        }
        OriginalOpenIdentity::Legacy(expected) => key == expected,
    }
}

/// Rule — Qualify the actual digest and completion time before asking about Open identity.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    requires original_open_identity_has_one_answer(digest, completed_at, identity),
    ensures original_open_receipt_validation_result(digest, completed_at, identity, accepted),
))]
pub fn original_open_receipt_validation<F: FnOnce() -> bool>(
    digest: &str,
    completed_at: &str,
    identity: F,
) -> bool {
    if !valid_sha256(digest) || cma_types::seconds_from_rfc3339(completed_at).is_none() {
        return false;
    }
    identity()
}

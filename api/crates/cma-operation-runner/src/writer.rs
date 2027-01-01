//! Decisions on the observations made under the store lock or transaction.

use cma_sandbox_domain::lease::{budget_seconds, ActiveOpLease, MajorOpKind, OpExecPhase};
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus};

use crate::claim::{workspace_claim, Action, ClaimCustody, WorkspaceClaim};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("writer_spec.rs");

/// Parent facts shared by both stores. The database also checks cold creation custody.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParentSnapshot<'a> {
    pub parent_owner: &'a str,
    pub workspace_owner: &'a str,
    pub create_owns_workspace: bool,
    pub archive_pending: bool,
    pub capturing: bool,
    pub deferred: bool,
    pub bootstrap_ready: bool,
    pub status: SandboxStatus,
}

/// Rule — A claim needs matching ownership, no conflicting parent work and a ready deferred bootstrap.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures parent_result(parent, result)))]
pub fn parent_allows_claim(parent: ParentSnapshot<'_>) -> bool {
    parent.parent_owner == parent.workspace_owner
        && !parent.create_owns_workspace
        && !parent.archive_pending
        && !parent.capturing
        && (!parent.deferred || parent.bootstrap_ready)
        && !matches!(
            parent.status,
            SandboxStatus::Rotating | SandboxStatus::Reviving
        )
}

/// Rule — Only a due Workspace with a matching snapshot and eligible parent enters a memory claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_claim_kind_result(
    expected_matches, parent, schedule, now, result,
)))]
pub fn memory_claim_kind(
    expected_matches: bool,
    parent: ParentSnapshot<'_>,
    schedule: WorkSchedule<'_>,
    now: &str,
) -> Option<MajorOpKind> {
    let status = schedule.status;
    if !expected_matches || !parent_allows_claim(parent) || !due(schedule, now) {
        return None;
    }
    match status {
        WorkspaceStatus::Preparing => Some(MajorOpKind::CreateWorkspace),
        WorkspaceStatus::Removing => Some(MajorOpKind::RemoveWorkspace),
        WorkspaceStatus::Ready | WorkspaceStatus::Failed | WorkspaceStatus::Removed => None,
    }
}

/// A stored null is present. A missing or ill-typed match projection is a refusal.
/// Rule — Only a present binding with an affirmative projection may authorize decoding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_result(present, projection, result)))]
pub fn binding(present: bool, projection: Option<bool>) -> Option<bool> {
    if present {
        Some(matches!(projection, Some(true)))
    } else {
        None
    }
}

/// Rule — A numbered write authorizes only the fence selected for this claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures applied_result(selected, returned, result)))]
pub fn applied(selected: u64, returned: Option<u64>) -> bool {
    matches!(returned, Some(fence) if fence == selected)
}

/// Observed transaction resolution, after the parent and both claims have been staged.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Commit<E> {
    Committed,
    Retry,
    Unknown(E),
    Failed(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grant<E> {
    Granted,
    Declined,
    Unavailable(E),
}

/// Rule — A confirmed commit alone grants work. An uncertain or failed commit is unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grant_result(commit, result)))]
pub fn grant<E>(commit: Commit<E>) -> Grant<E> {
    match commit {
        Commit::Committed => Grant::Granted,
        Commit::Retry => Grant::Declined,
        Commit::Unknown(error) | Commit::Failed(error) => Grant::Unavailable(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Invalid,
    Conflict,
    Empty,
    Read,
}

/// Rule — Validate the page and placement cursor before protocol and empty-scope checks.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures page_result(limit, maximum, scope, cursor_revision, protocol, result)))]
pub fn page(
    limit: u16,
    maximum: u16,
    scope: &cma_sandbox_domain::placement::WorkScope<'_>,
    cursor_revision: Option<u64>,
    protocol: u32,
) -> Page {
    if limit == 0
        || limit > maximum
        || matches!(cursor_revision, Some(revision) if revision != scope.placement_revision)
    {
        Page::Invalid
    } else if scope.protocol != protocol {
        Page::Conflict
    } else if scope.buckets.is_empty() {
        Page::Empty
    } else {
        Page::Read
    }
}

/// Rule — A nonempty page carries a continuation exactly at the requested limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures continuation_result(len, limit, result)))]
pub fn continuation(len: usize, limit: u16) -> bool {
    len != 0 && len == limit as usize
}

/// Rule — A publication must hold both live leases under the same member and operation kind.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures live_result(content_matches, status, work_until, work_owner, lease, now, result)))]
pub fn live(
    content_matches: bool,
    status: WorkspaceStatus,
    work_until: Option<i64>,
    work_owner: &str,
    lease: &ActiveOpLease,
    now: i64,
) -> bool {
    let numbered = lease.observe();
    content_matches
        && matches!(work_until, Some(expiry) if expiry > now)
        && numbered.until_ms > now
        && work_owner == numbered.owner
        && matches!(
            (status, numbered.kind),
            (WorkspaceStatus::Preparing, MajorOpKind::CreateWorkspace)
                | (WorkspaceStatus::Removing, MajorOpKind::RemoveWorkspace)
        )
}

/// Rule — Publication must match the current write fence and both witnesses of the original effect.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authority_result(current, supplied, effect_origin, result)))]
pub fn authority(current: &ActiveOpLease, supplied: &ActiveOpLease, effect_origin: u64) -> bool {
    let current = current.observe();
    let supplied = supplied.observe();
    current.id == supplied.id
        && current.fence == supplied.fence
        && current.owner == supplied.owner
        && current.kind as u8 == supplied.kind as u8
        && current.phase as u8 == supplied.phase as u8
        && current.deadline_ms == supplied.deadline_ms
        && current.origin == supplied.origin
        && current.origin == effect_origin
}

/// The store observation before constructing admission evidence from the lease.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ObservedCustody {
    Memory,
    Mongo {
        binding_matches: Option<bool>,
        origin_key_present: bool,
    },
}

/// Rule — Derive admission evidence from the decoded lease and its raw binding before selecting custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observed_action_result(lease, kind, custody, request, result)))]
pub fn observed_action(
    lease: &ActiveOpLease,
    kind: MajorOpKind,
    custody: ObservedCustody,
    request: &ClaimRequest,
) -> Action {
    let observed = lease.observe();
    let custody = match custody {
        ObservedCustody::Memory => ClaimCustody::Memory,
        ObservedCustody::Mongo {
            binding_matches: Some(true),
            ..
        } => ClaimCustody::MongoBound,
        ObservedCustody::Mongo {
            binding_matches: Some(false),
            ..
        } => return Action::Decline,
        ObservedCustody::Mongo {
            binding_matches: None,
            origin_key_present,
        } => ClaimCustody::MongoUnbound {
            executing: matches!(observed.phase, OpExecPhase::Executing),
            admitted_fence_present: origin_key_present,
            deadline_at_ms: observed.deadline_ms,
            budget_ms: budget_seconds(kind) as i64 * 1_000,
        },
    };
    workspace_claim(WorkspaceClaim {
        expected_kind: observed.kind as u8 == kind as u8,
        incumbent_holder: observed.owner,
        requesting_holder: request.holder.as_str(),
        lease_until_ms: observed.until_ms,
        now_ms: request.now_ms,
        custody,
    })
}

/// One next write for a creation after the probe permits starting or decoding.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreationSnapshot<'a> {
    First {
        operation_id: String,
    },
    Existing {
        lease: &'a ActiveOpLease,
        custody: ObservedCustody,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClaimRequest {
    pub holder: String,
    pub now_ms: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LeasePlan {
    Decline,
    Conflict,
    Resume,
    Replace(ActiveOpLease),
    Restart(ActiveOpLease),
}

/// Rule — Apply the selected creation custody to the observed lease and keep the domain constructor's full frame.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_result(snapshot, request, result)))]
pub fn plan_creation(snapshot: CreationSnapshot<'_>, request: ClaimRequest) -> LeasePlan {
    let next = match snapshot {
        CreationSnapshot::First { operation_id } => ActiveOpLease::successor(
            None,
            operation_id,
            MajorOpKind::CreateWorkspace,
            request.holder,
            request.now_ms,
        ),
        CreationSnapshot::Existing { lease, custody } => {
            let action = observed_action(lease, MajorOpKind::CreateWorkspace, custody, &request);
            match action {
                Action::Decline => return LeasePlan::Decline,
                Action::Resume => return LeasePlan::Resume,
                Action::Reacquire => lease.reacquire_expired(request.now_ms),
                Action::Transfer => lease.take_over(request.holder, request.now_ms),
            }
        }
    };
    match next {
        Some(lease) => LeasePlan::Replace(lease),
        None => LeasePlan::Conflict,
    }
}

/// What was observed about an undispatched removal before claiming its custody.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RemovalSnapshot<'a> {
    pub workspace_status: WorkspaceStatus,
    pub lease: &'a ActiveOpLease,
    pub custody: ObservedCustody,
    pub target_present: bool,
    pub valid_removal: bool,
    pub successor_id: String,
}

/// Rule — Restart only a valid expired, unpinned removal at its deadline; otherwise apply the usual custody rule.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_result(snapshot, request, result)))]
pub fn plan_removal(snapshot: RemovalSnapshot<'_>, request: ClaimRequest) -> LeasePlan {
    if !matches!(snapshot.workspace_status, WorkspaceStatus::Removing) {
        return LeasePlan::Decline;
    }
    let lease = snapshot.lease;
    let observed = lease.observe();
    let action = observed_action(
        lease,
        MajorOpKind::RemoveWorkspace,
        snapshot.custody,
        &request,
    );
    match action {
        Action::Decline => return LeasePlan::Decline,
        Action::Resume => return LeasePlan::Resume,
        Action::Reacquire | Action::Transfer => {}
    }
    if !snapshot.target_present && snapshot.valid_removal && observed.deadline_ms <= request.now_ms
    {
        if let Some(lease) = ActiveOpLease::successor(
            Some(lease),
            snapshot.successor_id,
            MajorOpKind::RemoveWorkspace,
            request.holder.clone(),
            request.now_ms,
        ) {
            return LeasePlan::Restart(lease);
        }
    }
    let next = if matches!(action, Action::Reacquire) {
        lease.reacquire_expired(request.now_ms)
    } else {
        lease.take_over(request.holder, request.now_ms)
    };
    match next {
        Some(lease) => LeasePlan::Replace(lease),
        None => LeasePlan::Conflict,
    }
}

/// Limit the ordinary lease by the numbered expiry. These are already the
/// exact bytes the respective store exposes, including clock rounding.
/// Rule — Use the earlier of the two encoded expiry stamps.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures expiry_result(requested, numbered, result)))]
pub fn cap_expiry(requested: String, numbered: String) -> String {
    let requested_text = requested.as_str();
    let numbered_text = numbered.as_str();
    if numbered_expiry_first(requested_text.as_bytes(), numbered_text.as_bytes()) {
        numbered
    } else {
        requested
    }
}

/// Rule — The numbered expiry wins exactly when it precedes the request in byte order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures expiry_choice_result(requested, numbered, result)))]
pub fn numbered_expiry_first(requested: &[u8], numbered: &[u8]) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant i <= numbered.len(), i <= requested.len(), forall|j: int| 0 <= j < i ==> numbered@[j] == requested@[j], decreases numbered.len() - i))]
    while i < numbered.len() && i < requested.len() {
        if numbered[i] != requested[i] {
            return numbered[i] < requested[i];
        }
        i += 1;
    }
    numbered.len() < requested.len()
}

/// Rule — A proposed new content revision must be the representable successor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revision_result(previous, result)))]
pub fn next_revision(previous: u64) -> Option<u64> {
    previous.checked_add(1)
}

/// Rule — A committed revision follows the previous one exactly once, with no wraparound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures committed_revision_follows_result(previous, committed, result)))]
pub fn committed_revision_follows(previous: u64, committed: u64) -> bool {
    matches!(next_revision(previous), Some(next) if next == committed)
}

/// Parent authority carried by a publication request or read under the lock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PublicationParent<'a> {
    pub revision: u64,
    pub status: SandboxStatus,
    pub key_generation: u64,
    pub lease: Option<&'a ActiveOpLease>,
}

/// Rule — A publication must match the exact parent revision, status, key and optional lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_parent_result(actual, supplied, result)))]
pub fn publication_parent_matches(
    actual: PublicationParent<'_>,
    supplied: PublicationParent<'_>,
) -> bool {
    actual.revision == supplied.revision
        && actual.status as u8 == supplied.status as u8
        && actual.key_generation == supplied.key_generation
        && match (actual.lease, supplied.lease) {
            (None, None) => true,
            (Some(actual), Some(supplied)) => actual.renews(supplied) && supplied.renews(actual),
            _ => false,
        }
}

/// The runtime and home identity carried in a Workspace target pin.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PublicationTarget<'a> {
    pub runtime: &'a str,
    pub generation: u64,
    pub boot: &'a str,
    pub home: &'a str,
}

/// Rule — The current target must be pinned with the same runtime, generation, boot and home.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_target_result(pinned, current, result)))]
pub fn publication_target_matches(
    pinned: Option<PublicationTarget<'_>>,
    current: PublicationTarget<'_>,
) -> bool {
    let Some(pinned) = pinned else {
        return false;
    };
    pinned.runtime == current.runtime
        && pinned.generation == current.generation
        && pinned.boot == current.boot
        && pinned.home == current.home
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NumberedBinding {
    pub work_fence: u64,
    pub write_fence: u64,
    pub origin: u64,
}

/// Rule — Bind ordinary custody to the selected write fence and the original effect identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures numbered_binding_result(work_fence, lease, result)))]
pub fn numbered_binding(work_fence: u64, lease: &ActiveOpLease) -> NumberedBinding {
    let observed = lease.observe();
    NumberedBinding {
        work_fence,
        write_fence: observed.fence,
        origin: observed.origin,
    }
}

/// Selected operation, binding and the single ordinary expiry for all mirrors.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PairedWrite<'a> {
    pub numbered: &'a ActiveOpLease,
    pub binding: NumberedBinding,
    pub ordinary_expiry: String,
}

/// Rule — Pair the exact selected numbered lease and its binding with the capped ordinary expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures paired_result(lease, work_fence, requested, numbered_expiry, result)))]
pub fn paired_write(
    lease: &ActiveOpLease,
    work_fence: u64,
    requested: String,
    numbered_expiry: String,
) -> PairedWrite<'_> {
    PairedWrite {
        numbered: lease,
        binding: numbered_binding(work_fence, lease),
        ordinary_expiry: cap_expiry(requested, numbered_expiry),
    }
}

/// Ordinary Workspace scheduling values read before advancing custody.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkSchedule<'a> {
    pub status: WorkspaceStatus,
    pub ready_at: &'a str,
    pub lease_until: Option<&'a str>,
}

/// Rule — Pending creation or removal is due at or after both the ready stamp and any ordinary expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures due_result(schedule, now, result)))]
pub fn due(schedule: WorkSchedule<'_>, now: &str) -> bool {
    matches!(
        schedule.status,
        WorkspaceStatus::Preparing | WorkspaceStatus::Removing
    ) && !numbered_expiry_first(schedule.ready_at.as_bytes(), now.as_bytes())
        && match schedule.lease_until {
            Some(until) => !numbered_expiry_first(until.as_bytes(), now.as_bytes()),
            None => true,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OrdinaryWrite {
    InvalidLease,
    Exhausted,
    Install { fence: u64, next_fence: u64 },
}

/// Rule — Check the holder and expiry before allocating ordinary custody and advancing its fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ordinary_result(fence, holder, now, until, result)))]
pub fn ordinary_write(fence: u64, holder: &str, now: &str, until: &str) -> OrdinaryWrite {
    if !cma_runtime_wire::has_non_whitespace(holder)
        || !numbered_expiry_first(until.as_bytes(), now.as_bytes())
    {
        return OrdinaryWrite::InvalidLease;
    }
    match fence.checked_add(1) {
        Some(next_fence) => OrdinaryWrite::Install { fence, next_fence },
        None => OrdinaryWrite::Exhausted,
    }
}

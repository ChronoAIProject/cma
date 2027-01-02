//! Decisions over facts captured by the access services.

use cma_runtime_wire::resource_execution_protocol::{
    same_barrier_request, BarrierRequestV1, Digest, EffectOutcome, ExecutionBasisV1, ExecutionKey,
    Generation, GrantFamilyKey, IndependentAuthorityV1, MemberKey, OpaqueId, ProtectedCapability,
    RevocationKeyV1,
};
use cma_sandbox_domain::access_audit::ResourceAuthorizationAudit;
use cma_sandbox_domain::share_change::ShareChange;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus, WorkspaceStatus, WorktreeStatus};
use cma_types::{
    resource_access::{
        AccessError, AccessPurpose, AgentShareAudience, CredentialContext, CredentialSource,
        MembershipError, OrganizationRole, ResourceActor, ResourceAuthorityObservation,
        ResourceAuthorizationBasis, ResourceCapability, ResourceGrantObservation, ResourceOwner,
        ResourceScope, ResourceSelector, ResourceShare, ResourceTarget, ShareMode, SharingIsolation,
        MAX_ACTIVE_RESOURCE_SHARES,
    },
    AgentId, Capability, SandboxId, SubjectId,
};

use crate::{audit::AuditResource, binding::BindingLineage, revocations::{ExecutionError, FrozenRevocation}};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Ordinary Rust erases these proof hints. The specification imports Verus's macro.
mod proof_annotations {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($tokens:tt)*) => {};
    }
    pub(super) use proof;
}

#[allow(unused_imports)]
use proof_annotations::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PolicyOrganizationEvidence<'a> {
    pub issuer: &'a str,
    pub organization: &'a SubjectId,
    pub admitted_by: &'a ResourceActor,
    pub verified_at: &'a str,
}

// Rule — Personal ownership has no organization evidence. Organization
// ownership requires matching, attributable proof and a valid resource fence.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures policy_sidecar_result(sandbox, created_at, owner, evidence, revision, valid)))]
pub fn policy_sidecar_valid(
    sandbox: &SandboxId,
    created_at: &str,
    owner: &ResourceOwner,
    evidence: Option<PolicyOrganizationEvidence<'_>>,
    revision: u64,
) -> bool {
    use cma_types::{nonblank, seconds_from_rfc3339};

    let subject = match (owner, evidence) {
        (ResourceOwner::Person { subject }, None) => subject,
        (ResourceOwner::Organization { subject }, Some(evidence)) => {
            if !same_subject(evidence.organization, subject)
                || !nonblank(evidence.issuer)
                || seconds_from_rfc3339(evidence.verified_at).is_none()
                || evidence.admitted_by.ordinary_subject().is_none()
            {
                return false;
            }
            subject
        }
        _ => return false,
    };
    nonblank(sandbox.as_str())
        && nonblank(subject.as_str())
        && seconds_from_rfc3339(created_at).is_some()
        && revision != 0
        && revision <= i64::MAX as u64
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PolicyIncarnation<'a> {
    pub sandbox: &'a SandboxId,
    pub created_at: &'a str,
    pub owner: &'a ResourceOwner,
}

// Rule — A sidecar must name the exact live Sandbox, creation and owner.
// Its owner variant decides personal versus organization ownership.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures policy_incarnation_result(retained, live_sandbox, live_created_at, live_owner, out)))]
pub fn policy_incarnation(
    retained: PolicyIncarnation<'_>,
    live_sandbox: &SandboxId,
    live_created_at: &str,
    live_owner: &SubjectId,
) -> Option<bool> {
    let (subject, personal) = match retained.owner {
        ResourceOwner::Person { subject } => (subject, true),
        ResourceOwner::Organization { subject } => (subject, false),
    };
    if retained.sandbox.as_str() != live_sandbox.as_str()
        || retained.created_at != live_created_at
        || !same_subject(subject, live_owner)
    {
        return None;
    }
    Some(personal)
}

// Rule — Every stored share carried by a scope must be valid and name the
// exact owner and resource selector for that scope.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retained_scope_shares_result(scope, shares@, valid)))]
pub fn retained_scope_shares_valid(scope: &ResourceScope, shares: &[ResourceShare]) -> bool {
    let mut next = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant next <= shares@.len(),
            forall |index: int| 0 <= index < next ==> retained_scope_share(scope, #[trigger] shares@[index]),
        decreases shares@.len() - next,
    ))]
    while next < shares.len() {
        let share = &shares[next];
        if !share.validate() || !share_scope_matches(&share.owner, Some(&share.selector), scope) {
            proof! {
                assert(!retained_scope_share(scope, shares@[next as int]));
                assert(exists |index: int| 0 <= index < shares@.len()
                    && !retained_scope_share(scope, #[trigger] shares@[index]));
            }
            return false;
        }
        next += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeShareHeader {
    Valid,
    Capacity,
    Corrupt,
}

// Rule — Refuse over-capacity snapshots first. Each retained share must
// have a distinct identity and a revision covered by the current policy.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures scope_share_header_result(shares@, policy_revision, out)))]
pub fn scope_share_header(
    shares: &[ResourceShare],
    policy_revision: Option<u64>,
) -> ScopeShareHeader {
    if !active_shares_allowed(shares.len()) {
        return ScopeShareHeader::Capacity;
    }
    let Some(revision) = policy_revision else {
        return if shares.is_empty() {
            ScopeShareHeader::Valid
        } else {
            ScopeShareHeader::Corrupt
        };
    };
    let mut next = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant next <= shares@.len(), shares@.len() <= 128,
            policy_revision == Some(revision),
            forall |index: int| 0 <= index < next ==> #[trigger] shares@[index].revision <= revision,
            forall |left: int, right: int| #![trigger shares@[left], shares@[right]]
                0 <= left < right < next ==> shares@[left].id@ != shares@[right].id@,
        decreases shares@.len() - next,
    ))]
    while next < shares.len() {
        let share = &shares[next];
        if share.revision > revision {
            proof! {
                assert(exists |index: int| 0 <= index < shares@.len()
                    && #[trigger] shares@[index].revision > revision);
            }
            return ScopeShareHeader::Corrupt;
        }
        let mut earlier = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant earlier <= next < shares@.len(), shares@.len() <= 128,
                policy_revision == Some(revision), *share == shares@[next as int],
                forall |index: int| 0 <= index < earlier ==> #[trigger] shares@[index].id@ != share.id@,
            decreases next - earlier,
        ))]
        while earlier < next {
            if shares[earlier].id.as_str() == share.id.as_str() {
                proof! {
                    assert(exists |left: int, right: int| #![trigger shares@[left], shares@[right]]
                        0 <= left < right < shares@.len() && shares@[left].id@ == shares@[right].id@);
                }
                return ScopeShareHeader::Corrupt;
            }
            earlier += 1;
        }
        proof! {
            assert forall |left: int, right: int|
                0 <= left < right <= next implies shares@[left].id@ != shares@[right].id@ by {
                if right == next {
                    assert(shares@[left].id@ != share.id@);
                }
            }
        }
        next += 1;
    }
    ScopeShareHeader::Valid
}

// Rule — A personal Sandbox fence may only use a snapshot of the root itself.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures personal_snapshot_root_only_result(workspace, worktree, agent, out)))]
pub fn personal_snapshot_root_only<W, T, A>(
    workspace: Option<&W>,
    worktree: Option<&T>,
    agent: Option<&A>,
) -> bool {
    workspace.is_none() && worktree.is_none() && agent.is_none()
}

// Rule — A personal Sandbox fence requires the exact requested Sandbox and
// a captured root with a nonblank identity, owner and positive revision.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures personal_scope_root_result(target, sandbox, owner, revision, valid)))]
pub fn personal_scope_root_valid(
    target: &ResourceTarget,
    sandbox: &SandboxId,
    owner: &SubjectId,
    revision: u64,
) -> bool {
    let ResourceTarget::Sandbox { sandbox_id } = target else {
        return false;
    };
    sandbox.as_str() == sandbox_id.as_str()
        && cma_types::nonblank(sandbox.as_str())
        && cma_types::nonblank(owner.as_str())
        && revision != 0
}

// Rule — Keep conversation IDs bounded and reject edge whitespace or control scalars.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures agent_tool_conversation_id_result(value, out)))]
#[allow(clippy::needless_as_bytes)]
pub fn agent_tool_conversation_id(value: &str) -> bool {
    if value.as_bytes().len() > 512 {
        return false;
    }
    let mut edges = value.chars();
    let Some(first) = edges.next() else {
        return false;
    };
    let last = edges.next_back().unwrap_or(first);
    !first.is_whitespace()
        && !last.is_whitespace()
        && !value.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(found: bool => ensures found == agent_tool_control_scalar(scalar)))]
            |scalar: char| {
                // Unicode General Category Cc consists of these two ranges.
                scalar <= '\u{1f}' || ('\u{7f}'..='\u{9f}').contains(&scalar)
            },
        )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentToolWorktree {
    Ready,
    NeedsLiveStartFence,
    Unavailable,
}

// Rule — A Creating Worktree needs a live start fence, and a Ready Worktree needs no fence.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures agent_tool_worktree_access_result(status, out)))]
pub fn agent_tool_worktree_access(status: WorktreeStatus) -> AgentToolWorktree {
    match status {
        WorktreeStatus::Creating => AgentToolWorktree::NeedsLiveStartFence,
        WorktreeStatus::Ready => AgentToolWorktree::Ready,
        _ => AgentToolWorktree::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AgentToolLineage<'a> {
    pub agent: &'a AgentId,
    pub attached_agent: Option<&'a AgentId>,
    pub agent_status: AgentStatus,
    pub stopped_at: Option<&'a str>,
    pub deleted_at: Option<&'a str>,
    pub stop_requested: bool,
    pub sandbox_status: SandboxStatus,
    pub workspace_status: WorkspaceStatus,
    pub worktree: AgentToolWorktree,
    pub live_start_fence: Option<u64>,
}

// Rule — Attachment requires current parents and the exact live or restarting Agent without stop evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures agent_tool_lineage_current_result(lineage, out)))]
pub fn agent_tool_lineage_current(lineage: AgentToolLineage<'_>) -> bool {
    let worktree_authorized = match lineage.worktree {
        AgentToolWorktree::Ready => true,
        AgentToolWorktree::NeedsLiveStartFence => {
            agent_tool_enrollment_fence(lineage.live_start_fence)
        }
        AgentToolWorktree::Unavailable => false,
    };
    (lineage.agent_status.is_live() || matches!(lineage.agent_status, AgentStatus::Restarting))
        && !lineage.stop_requested
        && lineage.stopped_at.is_none()
        && lineage.deleted_at.is_none()
        && matches!(lineage.sandbox_status, SandboxStatus::Active)
        && matches!(lineage.workspace_status, WorkspaceStatus::Ready)
        && worktree_authorized
        && matches!(lineage.attached_agent, Some(attached) if attached.as_str() == lineage.agent.as_str())
}

// Rule — The enrollment check is available only before an Agent has become ready or published a conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures agent_tool_initial_candidate_result(status, ready_at, conversation, out)))]
pub fn agent_tool_initial_candidate(
    status: AgentStatus,
    ready_at: Option<&str>,
    conversation: Option<&str>,
) -> bool {
    matches!(status, AgentStatus::Starting) && ready_at.is_none() && conversation.is_none()
}

// Rule — An eligible initial Agent needs a live start fence supplied by the lease reader.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures agent_tool_enrollment_fence_result(live_fence, out)))]
pub fn agent_tool_enrollment_fence(live_fence: Option<u64>) -> bool {
    live_fence.is_some()
}

// Rule — Only the requested runtime with a nonzero retained generation can supply attachment authority.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures agent_tool_runtime_current_result(stored, requested, generation, out)))]
pub fn agent_tool_runtime_current(stored: &str, requested: &str, generation: Option<u64>) -> bool {
    stored == requested && matches!(generation, Some(value) if value > 0)
}

// Rule — Keep the supplied exclusive cursor and seek one extra row for continuation.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures artifact_page_bounds_result(cursor, limit, out)))]
pub fn artifact_page_bounds(cursor: Option<&str>, limit: u16) -> (Option<&str>, i64) {
    (cursor, i64::from(limit) + 1)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OpeningTask<T> {
    Pending(T),
    Absent,
}

// Rule — Reuse the exact pending task when one exists. A missing task
// requires a standing check from the account source.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures opening_task_selection(pending, out)))]
pub fn opening_task<T>(pending: Option<T>) -> OpeningTask<T> {
    match pending {
        Some(task) => OpeningTask::Pending(task),
        None => OpeningTask::Absent,
    }
}

// Rule — A provider observation may narrow authority only for the exact
// current principal, credential and sole requested organization.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures provider_membership_result(principal, requested_credential, observed_credential, requested_caller, observed_caller, organization, memberships@, out)))]
pub fn provider_membership(
    principal: bool,
    requested_credential: &CredentialContext,
    observed_credential: &CredentialContext,
    requested_caller: &SubjectId,
    observed_caller: &SubjectId,
    organization: &SubjectId,
    memberships: &[&SubjectId],
) -> bool {
    principal
        && same_membership_credential(requested_credential, observed_credential)
        && same_subject(requested_caller, observed_caller)
        && memberships.len() == 1
        && same_subject(memberships[0], organization)
}

// Rule — Retain the exact accepted evidence. A missing membership contributes
// nothing. A provider error or a response for a different authority is unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(out =>
    requires stream_provider_answer(evidence, qualify),
    ensures stream_provider_result(evidence, qualify, out),
))]
pub fn stream_provider_evidence<T>(
    evidence: Result<T, MembershipError>,
    qualify: impl FnOnce(&T) -> bool,
) -> Result<Option<T>, MembershipError> {
    match evidence {
        Ok(context) => {
            if qualify(&context) {
                Ok(Some(context))
            } else {
                Err(MembershipError::Unavailable)
            }
        }
        Err(MembershipError::NotMember) => Ok(None),
        Err(_) => Err(MembershipError::Unavailable),
    }
}

// Rule — An unavailable membership provider explains a refusal when the
// refreshed decision would otherwise deny. A successful decision still wins.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RefreshRefusal<E> {
    ProviderUnavailable,
    Access(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures refreshed_membership_result(authorization, unavailable, out)))]
pub fn refreshed_membership<E>(
    authorization: Result<(), E>,
    unavailable: bool,
) -> Result<(), RefreshRefusal<E>> {
    match authorization {
        Err(_) if unavailable => Err(RefreshRefusal::ProviderUnavailable),
        Err(error) => Err(RefreshRefusal::Access(error)),
        Ok(()) => Ok(()),
    }
}

// Rule — Bound organization discovery independently of the Agent page.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures inventory_fanout_result(count, out)))]
pub fn inventory_fanout(count: usize) -> bool {
    count <= 128
}

// Rule — An inventory lookup names one nonempty, bounded, trimmed identifier.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures inventory_subject_result(text, out)))]
#[allow(clippy::needless_as_bytes)]
pub fn inventory_subject(text: &str) -> bool {
    let bytes = text.as_bytes().len();
    if bytes == 0 || bytes > 128 {
        return false;
    }
    let mut chars = text.chars();
    match chars.next() {
        None => false,
        Some(first) => !first.is_whitespace() && !chars.next_back().unwrap_or(first).is_whitespace(),
    }
}

/// A provider cannot add a grant. Only its actual capability list can retain one.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures provider_grant_result(grants@, capability, out)))]
pub fn provider_has_grant(grants: &[Capability], capability: Capability) -> bool {
    grants.contains(&capability)
}

// Rule — An explicit request must retain any refusal. Only a discovered
// choice whose membership was removed can be omitted.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures inventory_choice_result(evidence, discovered, not_member, out)))]
pub fn inventory_choice<T, E>(
    evidence: Result<T, E>,
    discovered: bool,
    not_member: bool,
) -> Result<Option<T>, E> {
    match evidence {
        Ok(value) => Ok(Some(value)),
        Err(_) if discovered && not_member => Ok(None),
        Err(error) => Err(error),
    }
}

// Rule — Project the original validated organization IDs in request order.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures retained_inventory_ids(organizations@, out@)))]
pub fn inventory_ids<T>(organizations: &[(SubjectId, T)]) -> Vec<SubjectId> {
    let mut ids = Vec::with_capacity(organizations.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index == ids@.len() <= organizations@.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] ids@[i].0@ == organizations@[i].0.0@,
        decreases organizations.len() - index
    ))]
    while index < organizations.len() {
        ids.push(SubjectId(organizations[index].0.as_str().to_string()));
        index += 1;
    }
    ids
}

// Rule — An available grant wins. Expiration requires revalidation. Missing
// authority is forbidden for visible resources and hidden otherwise.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures required_capability(allowed, present, granted_count, out)))]
pub fn require_capability(
    allowed: bool,
    present: bool,
    granted_count: usize,
) -> Result<(), AccessError> {
    if allowed {
        Ok(())
    } else if present {
        Err(AccessError::RevalidationRequired)
    } else if granted_count == 0 {
        Err(AccessError::NotFound)
    } else {
        Err(AccessError::Forbidden)
    }
}

// Rule — Independent authority stays live. A held grant expires only when
// the recorded deadline has passed or been reached.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures live_capability(independent, present, deadline_live, out)))]
pub fn allows_capability(independent: bool, present: bool, deadline_live: Option<bool>) -> bool {
    independent || (present && !matches!(deadline_live, Some(false)))
}

// Rule — A personal resource belongs only to its exact subject. A matching
// organization name never confers personal ownership.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures personal_custody(caller, owner, out)))]
pub fn matches_personal_owner(caller: &SubjectId, owner: &ResourceOwner) -> bool {
    match owner {
        ResourceOwner::Person { subject } => same_subject(caller, subject),
        ResourceOwner::Organization { .. } => false,
    }
}

// Rule — Guild launch grants authorize only Agent send or interrupt and Sandbox wake.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures guild_launch_target_result(target, capability, out)))]
pub fn guild_launch_target(
    target: &ResourceTarget,
    capability: ResourceCapability,
) -> Result<ResourceCapability, AccessError> {
    match (target, capability) {
        (
            ResourceTarget::Agent { .. },
            ResourceCapability::Interact | ResourceCapability::OperateAgent,
        )
        | (ResourceTarget::Sandbox { .. }, ResourceCapability::ManageSandbox) => Ok(capability),
        _ => Err(AccessError::NotFound),
    }
}

// Rule — A Guild grant names one current personal owner, with every other owner hidden.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures guild_launch_owner_result(subject, actual, out)))]
pub fn require_guild_launch_owner(
    subject: &SubjectId,
    actual: &ResourceOwner,
) -> Result<(), AccessError> {
    if matches_personal_owner(subject, actual) {
        Ok(())
    } else {
        Err(AccessError::NotFound)
    }
}

// Rule — Identity follows the entire subject string.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures exact_subject(caller, owner, out)))]
pub fn same_subject(caller: &SubjectId, owner: &SubjectId) -> bool {
    caller.as_str() == owner.as_str()
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures owner_capability(same_subject, authorized, out)))]
pub fn grants_personal_owner(same_subject: bool, authorized: bool) -> bool {
    same_subject && authorized
}

/// A direct owner grant belongs to the exact caller with own-Sandbox authority.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures personal_owner_admission(caller, owner, capabilities@, out)))]
pub fn personal_owner_admitted(
    caller: &SubjectId,
    owner: &SubjectId,
    capabilities: &[Capability],
) -> bool {
    same_subject(caller, owner) && provider_has_grant(capabilities, Capability::UseOwnSandboxes)
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures current_opening(same_source, retained, requested, out)))]
pub fn opening_covers(same_source: bool, retained: &SubjectId, requested: &SubjectId) -> bool {
    same_subject(retained, requested) && same_source
}

// Rule — Only a matching subject may attempt the claim. Return success exactly
// when the claim changes from available to consumed.
#[cfg_attr(verus_keep_ghost, verus_spec(out =>
    requires standing_claim_answer(retained, requested, swap_claimed),
    ensures standing_claim_result(retained, requested, swap_claimed, out),
))]
pub fn claim_standing(
    retained: &SubjectId,
    requested: &SubjectId,
    swap_claimed: impl FnOnce() -> bool,
) -> bool {
    if !same_subject(retained, requested) {
        return false;
    }
    !swap_claimed()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevocationStage {
    Pending,
    EvidenceReceived,
    Effective,
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures status_stage(frozen, stopped, has_receipt, out)))]
pub fn revocation_stage(frozen: u32, stopped: u32, has_receipt: bool) -> Option<RevocationStage> {
    if has_receipt {
        if stopped != frozen {
            return None;
        }
        Some(RevocationStage::Effective)
    } else if stopped == frozen {
        Some(RevocationStage::EvidenceReceived)
    } else {
        Some(RevocationStage::Pending)
    }
}

// Rule — Record one completed retained member and its exact unresolved effect count.
#[cfg_attr(verus_keep_ghost, verus_spec(out => requires !completed || stopped < u32::MAX, unresolved as int + pending <= u32::MAX, ensures revocation_totals_result(stopped, unresolved, completed, pending, out)))]
pub fn revocation_totals(
    stopped: u32,
    unresolved: u32,
    completed: bool,
    pending: u32,
) -> (u32, u32) {
    let completed_count = if completed { 1 } else { 0 };
    (stopped + completed_count, unresolved + pending)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageAction {
    Read,
    End,
    Corrupt,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_PAGE_MEMBERS: u32 = 32;

/// Bound the execution store page and its optional effect cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures execution_page_limit_result(limit, effect_after, out)))]
pub fn execution_page_limit(limit: u32, effect_after: Option<u32>) -> Result<i64, ExecutionError> {
    if limit == 0
        || limit > MAX_PAGE_MEMBERS
        || matches!(effect_after, Some(after) if !revocation_effects_supported(after))
    {
        return Err(ExecutionError::Capacity);
    }
    Ok(limit as i64)
}

/// The pending scan retains the requested operation key and checks the page size.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures pending_revocation_bounds_result(after, limit, out)))]
pub fn pending_revocation_bounds(
    after: Option<&Digest>,
    limit: u32,
) -> Result<(Option<&Digest>, i64), ExecutionError> {
    let query_limit = execution_page_limit(limit, None)?;
    Ok((after, query_limit))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PendingRevocationPlan<'a> {
    pub phase: (&'static str, &'static str),
    pub after: Option<(&'static str, &'static str, &'a Digest)>,
    pub sort: (&'static str, i32),
    pub limit: i64,
}

/// Keep only pending operations in ascending ID order, after the requested cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures pending_revocation_plan_result(after, limit, out)))]
#[allow(clippy::manual_map)]
pub fn pending_revocation_plan(
    after: Option<&Digest>,
    limit: u32,
) -> Result<PendingRevocationPlan<'_>, ExecutionError> {
    let (cursor, limit) = pending_revocation_bounds(after, limit)?;
    let after = match cursor {
        Some(key) => Some(("_id", "$gt", key)),
        None => None,
    };
    Ok(PendingRevocationPlan {
        phase: ("phase", "pending"),
        after,
        sort: ("_id", 1),
        limit,
    })
}

/// The page must contain the next retained member at the expected ordinal.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures member_page_ordinal_result(expected, observed, out)))]
pub fn require_member_page_ordinal(
    expected: Option<u32>,
    observed: u32,
) -> Result<(), ExecutionError> {
    if matches!(expected, Some(next) if next == observed) {
        Ok(())
    } else {
        Err(ExecutionError::Corrupt)
    }
}

/// A short page must check for an omitted retained member.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures member_page_check_tail_result(rows, limit, out)))]
pub fn member_page_check_tail(rows: usize, limit: u32) -> bool {
    rows < limit as usize
}

/// A page that needs the tail check cannot leave any retained member unread.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures member_page_end_result(next, out)))]
pub fn require_member_page_end(next: Option<u32>) -> Result<(), ExecutionError> {
    if next.is_some() {
        Err(ExecutionError::Corrupt)
    } else {
        Ok(())
    }
}

/// Preserve the requested exclusive and frozen inclusive bounds of a member page.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures frozen_member_ordinals_result(after, frozen, out)))]
pub fn frozen_member_ordinals(after: u32, frozen: u32) -> Result<(i64, i64), ExecutionError> {
    if after > frozen {
        return Err(ExecutionError::EvidenceMismatch);
    }
    Ok((after as i64, frozen as i64))
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures erased_member_count_result(count, out)))]
pub fn erased_member_count(count: usize) -> Result<u32, ExecutionError> {
    if count > u32::MAX as usize {
        return Err(ExecutionError::Corrupt);
    }
    Ok(count as u32)
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures next_retained_ordinal_result(after, frozen, erased@, out)))]
pub fn next_retained_ordinal(after: u32, frozen: u32, erased: &[u32]) -> Option<u32> {
    let mut ordinal = after;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            after <= ordinal,
            forall |member: u32| after < member <= ordinal ==> #[trigger] erased@.contains(member),
        decreases frozen as int - ordinal
    ))]
    while ordinal < frozen {
        let next = ordinal + 1;
        let removed = erased.contains(&next);
        proof! {
            assert(removed == erased@.contains(next));
        }
        if !removed {
            return Some(next);
        }
        ordinal = next;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures page_action(size, awaiting_member, out)))]
pub fn revocation_page(size: usize, awaiting_member: bool) -> PageAction {
    if size == 0 && !awaiting_member {
        PageAction::End
    } else if size == 0 || size > MAX_PAGE_MEMBERS as usize {
        PageAction::Corrupt
    } else {
        PageAction::Read
    }
}

// Rule — Accept only the next retained ordinal from the frozen revocation epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures retained_member_rule(expected, observed, member_epoch, frozen_epoch, out)))]
pub fn revocation_member(
    expected: Option<u32>,
    observed: u32,
    member_epoch: Generation,
    frozen_epoch: Generation,
) -> bool {
    matches!(expected, Some(next) if next == observed) && member_epoch.get() == frozen_epoch.get()
}

/// Read the generated ID for creates and the retained ID for edits.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures share_lookup_id_result(change, proposed_id, out)))]
pub fn share_lookup_id<'a>(change: &'a ShareChange, proposed_id: &'a str) -> &'a str {
    match change {
        ShareChange::Create { .. } | ShareChange::CreateLink { .. } => proposed_id,
        ShareChange::RedeemLink { share_id, .. }
        | ShareChange::SetMode { share_id, .. }
        | ShareChange::Revoke { share_id } => share_id.as_str(),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareRecipientFence<'a> {
    None,
    Users(&'a [SubjectId]),
    Redeemer(&'a SubjectId),
}

/// Fence the named users of a new link or the single user redeeming a link.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures share_recipient_fence_result(change, out)))]
pub fn share_recipient_fence(change: &ShareChange) -> ShareRecipientFence<'_> {
    match change {
        ShareChange::CreateLink {
            audience: AgentShareAudience::Users { subjects },
            ..
        } => ShareRecipientFence::Users(subjects.as_slice()),
        ShareChange::RedeemLink { subject, .. } => ShareRecipientFence::Redeemer(subject),
        _ => ShareRecipientFence::None,
    }
}

// Rule — Index a policy by the exact custody kind and owner subject.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures policy_owner_index_result(owner, out)))]
pub fn policy_owner_index(owner: &ResourceOwner) -> (&'static str, &SubjectId) {
    match owner {
        ResourceOwner::Person { subject } => ("person", subject),
        ResourceOwner::Organization { subject } => ("organization", subject),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ShareIndex<'a> {
    pub selector_kind: &'static str,
    pub selector_id: &'a str,
    pub revoked: bool,
    pub accepted_subjects: Option<&'a [SubjectId]>,
}

// Rule — The stored index identifies the exact selector and revocation
// state. Accepted subjects exist only for links, preserving their order.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures share_index_result(share, out)))]
pub fn share_index(share: &cma_types::resource_access::ResourceShare) -> ShareIndex<'_> {
    let (selector_kind, selector_id) = match &share.selector {
        ResourceSelector::Agent { agent_id } => ("agent", agent_id.as_str()),
        ResourceSelector::Sandbox { sandbox_id } => ("sandbox", sandbox_id.as_str()),
    };
    let accepted_subjects = share.link.as_ref().map(
        #[cfg_attr(verus_keep_ghost, verus_spec(out: (&[SubjectId]) => ensures out@ == link.accepted_subjects@))]
        |link: &cma_types::resource_access::AgentShareLink| link.accepted_subjects.as_slice(),
    );
    ShareIndex {
        selector_kind,
        selector_id,
        revoked: share.revoked_at.is_some(),
        accepted_subjects,
    }
}

// Rule — The payload is checked by its type decoder. All other projected
// keys must agree with the complete retained document.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures projected_index_field_result(field, out)))]
pub fn projected_index_field(field: &str) -> bool {
    field != "record"
}

// Rule — Every expected field other than the decoded payload must match the retained index.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures index_projection_result(fields@, out)))]
pub fn index_projection_matches(fields: &[(&str, bool)]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= fields.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] fields@[i]).0@ == "record"@ || fields@[i].1,
        decreases fields.len() - index,
    ))]
    while index < fields.len() {
        let (key, matches) = fields[index];
        if projected_index_field(key) && !matches {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(fields@[index as int].0@ != "record"@ && !fields@[index as int].1);
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StartupEnvelope<'a> {
    pub owner: &'a ResourceOwner,
    pub actor: &'a ResourceActor,
    pub api_source: bool,
    pub message: bool,
    pub source_reference: &'a str,
    pub correlation: &'a str,
    pub continuation: bool,
    pub grant_revision: Option<u64>,
    pub replay_principal: Option<&'a str>,
}

// Rule — Startup authority belongs to the exact personal owner and a single
// original API message, within its original operation and without derived
// grant, replay or continuation authority.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures manual_startup_authority_result(envelope, operation, out)))]
pub fn manual_startup_authority(envelope: &StartupEnvelope<'_>, operation: &str) -> bool {
    let ResourceOwner::Person { subject: owner } = envelope.owner else {
        return false;
    };
    let actor_matches = match envelope.actor {
        ResourceActor::Human { subject }
        | ResourceActor::Api {
            subject,
            delegation_id: None,
        } => same_subject(subject, owner),
        _ => false,
    };
    envelope.api_source
        && envelope.message
        && envelope.source_reference == operation
        && envelope.correlation == operation
        && !envelope.continuation
        && envelope.grant_revision.is_none()
        && envelope.replay_principal.is_none()
        && actor_matches
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const EXECUTION_RECORD_PROTOCOL: i32 = 1;

// Rule — Only a retained envelope with the original protocol may be decoded.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures execution_envelope_result(tag, out)))]
pub fn execution_envelope_tag(tag: Option<i32>) -> Result<(), ExecutionError> {
    match tag {
        Some(EXECUTION_RECORD_PROTOCOL) => Ok(()),
        _ => Err(ExecutionError::Corrupt),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ExecutionRecordMode {
    Read,
    Write,
}

// Rule — Accept JSON through 64 KiB. Oversize new payloads exceed capacity;
// an oversize retained payload is corrupt.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures execution_record_size_result(mode, bytes, out)))]
pub fn execution_record_size(
    mode: ExecutionRecordMode,
    bytes: usize,
) -> Result<(), ExecutionError> {
    if bytes <= 64 * 1024 {
        Ok(())
    } else {
        Err(match mode {
            ExecutionRecordMode::Read => ExecutionError::Corrupt,
            ExecutionRecordMode::Write => ExecutionError::Capacity,
        })
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ErasureAttribution<'a> {
    pub owner: Option<&'a SubjectId>,
    pub actor: Option<&'a SubjectId>,
    pub share: Option<&'a OpaqueId>,
}

// Rule — Only a personal owner supplies a subject key. Preserve the original
// actor and share selection, even when the same person holds two roles.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures erasure_attribution_result(owner, actor, share, out)))]
pub fn erasure_attribution<'a>(
    owner: &'a ResourceOwner,
    actor: Option<&'a SubjectId>,
    share: Option<&'a OpaqueId>,
) -> ErasureAttribution<'a> {
    let person = match owner {
        ResourceOwner::Person { subject } => Some(subject),
        ResourceOwner::Organization { .. } => None,
    };
    ErasureAttribution {
        owner: person,
        actor,
        share,
    }
}

/// Keys decoded from a retained execution row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedErasureKeys<'a> {
    pub sandbox_id: &'a str,
    pub owner_subject: Option<&'a str>,
    pub actor_subject: Option<&'a str>,
    pub share_id: Option<&'a str>,
}

/// The additive attribution contains at most one field for each retained key.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures erasure_key_count_result(count, out)))]
pub fn erasure_key_count_supported(count: usize) -> bool {
    count <= 4
}

/// The decoder bounds each field name and requires a bounded BSON string.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures erasure_key_field_result(name, value, out)))]
#[allow(clippy::needless_as_bytes)]
pub fn erasure_key_field_supported(name: &str, value: Option<&str>) -> bool {
    name.as_bytes().len() <= 13 && matches!(value, Some(text) if text.as_bytes().len() <= 128)
}

/// Personal owner evidence whose serialized identity must match the basis.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedErasureOwner<'a> {
    pub subject: &'a str,
    pub expected: &'a Digest,
}

/// Check the retained actor and share, and identify any required owner check.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures retained_erasure_basis_result(keys, basis, out)))]
pub fn retained_erasure_basis<'a>(
    keys: &RetainedErasureKeys<'a>,
    basis: &'a ExecutionBasisV1,
) -> Result<Option<RetainedErasureOwner<'a>>, ExecutionError> {
    let share_matches = match (keys.share_id, basis.family()) {
        (Some(share), Some(family)) => share == family.share_id.as_str(),
        (None, None) => true,
        _ => false,
    };
    if !share_matches {
        return Err(ExecutionError::Corrupt);
    }
    let expected = match basis {
        ExecutionBasisV1::IndependentOwner { owner, .. } => {
            match (keys.actor_subject, keys.owner_subject) {
                (Some(actor), Some(subject)) if actor == subject => owner,
                _ => return Err(ExecutionError::Corrupt),
            }
        }
        ExecutionBasisV1::Independent {
            authority: IndependentAuthorityV1::ExternalBinding { .. },
            owner,
            ..
        } => owner,
        _ if keys.actor_subject.is_none() => return Err(ExecutionError::Corrupt),
        ExecutionBasisV1::Share { .. } => return Ok(None),
        ExecutionBasisV1::Independent { owner, .. } => owner,
    };
    match keys.owner_subject {
        None => Ok(None),
        Some(subject) => Ok(Some(RetainedErasureOwner { subject, expected })),
    }
}

/// The serialized personal owner digest must match the selected basis digest.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures retained_erasure_owner_result(owner, observed, out)))]
pub fn check_retained_erasure_owner(
    owner: &RetainedErasureOwner<'_>,
    observed: &Digest,
) -> Result<(), ExecutionError> {
    if observed.as_str() == owner.expected.as_str() {
        Ok(())
    } else {
        Err(ExecutionError::Corrupt)
    }
}

// Rule — A grant row may omit attribution. Present attribution names its share and has no actor.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures retained_grant_keys_result(keys, family, out)))]
pub fn retained_grant_keys(
    keys: Option<RetainedErasureKeys<'_>>,
    family: &GrantFamilyKey,
) -> Result<(), ExecutionError> {
    let Some(keys) = keys else {
        return Ok(());
    };
    if keys.actor_subject.is_some()
        || !matches!(keys.share_id, Some(share) if share == family.share_id.as_str())
    {
        return Err(ExecutionError::Corrupt);
    }
    Ok(())
}

// Rule — A grant is absent when both rows are absent and readable when both rows are present.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures retained_grant_pair_result(control, receipt, out)))]
pub fn retained_grant_pair<'a, T>(
    control: Option<&'a T>,
    receipt: Option<&'a T>,
) -> Result<Option<(&'a T, &'a T)>, ExecutionError> {
    match (control, receipt) {
        (None, None) => Ok(None),
        (Some(control), Some(receipt)) => Ok(Some((control, receipt))),
        _ => Err(ExecutionError::Corrupt),
    }
}

// Rule — A grant readback must belong to the requested origin.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures retained_grant_origin_result(origin, family, out)))]
pub fn check_retained_grant_origin(
    origin: &Digest,
    family: &GrantFamilyKey,
) -> Result<(), ExecutionError> {
    if origin.as_str() != family.origin.as_str() {
        return Err(ExecutionError::Corrupt);
    }
    Ok(())
}

// Rule — Attribution on a directly targeted Sandbox must name that Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures retained_member_target_result(keys, target, out)))]
pub fn check_retained_member_target(
    keys: &RetainedErasureKeys<'_>,
    target: &ResourceTarget,
) -> Result<(), ExecutionError> {
    if matches!(target, ResourceTarget::Sandbox { sandbox_id } if keys.sandbox_id != sandbox_id.as_str()) {
        return Err(ExecutionError::Corrupt);
    }
    Ok(())
}

// Rule — Revocation attribution must describe the retained family and intent.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures retained_revocation_keys_result(keys, operation, sandbox, owner, actor, out)))]
pub fn check_retained_revocation_keys(
    keys: &RetainedErasureKeys<'_>,
    operation: &RevocationKeyV1,
    sandbox: &SandboxId,
    owner: &ResourceOwner,
    actor: &ResourceActor,
) -> Result<(), ExecutionError> {
    let attribution = erasure_attribution(owner, actor.ordinary_subject(), None);
    let owner_matches = match (keys.owner_subject, attribution.owner) {
        (Some(retained), Some(subject)) => retained == subject.as_str(),
        (None, None) => true,
        _ => false,
    };
    let actor_matches = match (keys.actor_subject, attribution.actor) {
        (Some(retained), Some(subject)) => retained == subject.as_str(),
        (None, None) => true,
        _ => false,
    };
    if matches!(keys.share_id, Some(share) if share == operation.family.share_id.as_str())
        && keys.sandbox_id == sandbox.as_str()
        && owner_matches
        && actor_matches
    {
        Ok(())
    } else {
        Err(ExecutionError::Corrupt)
    }
}

// Rule — Find the exact Sandbox ID in the supplied erasure scope.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures erasure_scope_membership_result(sandbox_id, scope@, out)))]
pub fn erasure_scope_has_sandbox(sandbox_id: &str, scope: &[&str]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= scope@.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] scope@[i])@ != sandbox_id@,
        decreases scope.len() - index
    ))]
    while index < scope.len() {
        if scope[index] == sandbox_id {
            proof! {
                assert(scope@[index as int]@ == sandbox_id@);
                assert(erasure_scope_contains(sandbox_id, scope@));
            }
            return true;
        }
        index += 1;
    }
    false
}

/// An owner can erase rows for the personal Sandbox in the deletion scope.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures erasure_owner_result(keys, subject, sandboxes@, out)))]
pub fn owns_erasure_sandbox(
    keys: &RetainedErasureKeys<'_>,
    subject: &str,
    sandboxes: &[&str],
) -> bool {
    erasure_scope_has_sandbox(keys.sandbox_id, sandboxes)
        && matches!(keys.owner_subject, Some(owner) if owner == subject)
}

/// Actor erasure applies to personal rows outside the organization Sandbox set.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures erasure_actor_result(keys, subject, organization_sandboxes@, out)))]
pub fn matches_erasure_actor(
    keys: &RetainedErasureKeys<'_>,
    subject: &str,
    organization_sandboxes: &[&str],
) -> bool {
    keys.owner_subject.is_some()
        && !erasure_scope_has_sandbox(keys.sandbox_id, organization_sandboxes)
        && matches!(keys.actor_subject, Some(actor) if actor == subject)
}

/// A family's rows share a Sandbox, owner and share, independent of the actor.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures erasure_scope_result(left, right, out)))]
pub fn same_erasure_scope(left: &RetainedErasureKeys<'_>, right: &RetainedErasureKeys<'_>) -> bool {
    let same_owner = match (left.owner_subject, right.owner_subject) {
        (Some(left_owner), Some(right_owner)) => left_owner == right_owner,
        (None, None) => true,
        _ => false,
    };
    let same_share = match (left.share_id, right.share_id) {
        (Some(left_share), Some(right_share)) => left_share == right_share,
        (None, None) => true,
        _ => false,
    };
    left.sandbox_id == right.sandbox_id && same_owner && same_share
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErasureEffect {
    Settled,
    Corrupt,
    Retained,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ErasureEffectIdentity<'a> {
    pub registration: &'a Digest,
    pub grant: &'a ExecutionBasisV1,
    pub execution: &'a ExecutionKey,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ErasureMemberIdentity<'a> {
    pub registration: &'a Digest,
    pub basis: &'a ExecutionBasisV1,
    pub member: &'a MemberKey,
    pub effect_count: u32,
}

/// Check the indexed effect identity before considering its settlement.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures erasure_effect_result(effect, member, same_attribution, sequence, ordinal, outcome, out)))]
pub fn erasure_effect(
    effect: ErasureEffectIdentity<'_>,
    member: ErasureMemberIdentity<'_>,
    same_attribution: bool,
    sequence: u64,
    ordinal: u32,
    outcome: Option<EffectOutcome>,
) -> ErasureEffect {
    let execution_matches = match member.member {
        MemberKey::Execution { execution } => {
            effect.execution.command_id.as_str() == execution.command_id.as_str()
                && effect.execution.command_fingerprint.as_str()
                    == execution.command_fingerprint.as_str()
                && effect.execution.dispatch_sequence.get() == execution.dispatch_sequence.get()
                && effect.execution.prompt_id.as_str() == execution.prompt_id.as_str()
                && effect.execution.turn_id.as_str() == execution.turn_id.as_str()
                && effect.execution.agent_id.as_str() == execution.agent_id.as_str()
                && effect.execution.receiver.same_receiver(&execution.receiver)
                && effect.execution.attempt.get() == execution.attempt.get()
        }
        MemberKey::Release { .. } => false,
    };
    if ordinal > member.effect_count
        || sequence != u64::from(ordinal)
        || effect.registration.as_str() != member.registration.as_str()
        || matching_release_basis(effect.grant, member.basis).is_err()
        || !execution_matches
        || !same_attribution
    {
        ErasureEffect::Corrupt
    } else if revocation_effect_terminal(outcome) {
        ErasureEffect::Settled
    } else {
        ErasureEffect::Retained
    }
}

/// Erasure can proceed only when the scan covered the stored effect count.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures erasure_effects_complete_result(after, effect_count, out)))]
pub fn erasure_effects_complete(after: u32, effect_count: u32) -> bool {
    after == effect_count
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberErasure<'a> {
    Family(&'a GrantFamilyKey),
    Retained,
    Individual { record_barrier: bool },
}

/// Select the deletion scope from the stored family and execution permit.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures member_erasure_result(owned, family, has_permit, out)))]
pub fn member_erasure(
    owned: bool,
    family: Option<&GrantFamilyKey>,
    has_permit: bool,
) -> MemberErasure<'_> {
    match family {
        Some(family) if owned => MemberErasure::Family(family),
        // Foreign independent executions lack a revocation generation.
        None if !owned && has_permit => MemberErasure::Retained,
        family => MemberErasure::Individual {
            record_barrier: family.is_some(),
        },
    }
}

/// At most 256 family rows can be removed in one transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_ERASURE_FAMILY_ROWS: usize = 256;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FamilyErasureScan {
    pub query_limit: i64,
    pub accepts_row: bool,
}

/// Reserve one lookahead row and decide if the supplied prefix can accept it.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures erasure_family_scan_result(seen, out)))]
pub fn erasure_family_scan(seen: usize) -> FamilyErasureScan {
    FamilyErasureScan {
        query_limit: MAX_ERASURE_FAMILY_ROWS as i64 + 1,
        accepts_row: seen < MAX_ERASURE_FAMILY_ROWS,
    }
}

/// Open grants require the full current cohort. Other phases may have fewer.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures erasure_family_count_result(current, recorded, grant_is_open, out)))]
pub fn erasure_family_count_matches(current: u32, recorded: u32, grant_is_open: bool) -> bool {
    current <= recorded && (!grant_is_open || current == recorded)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErasureMemberGeneration {
    Foreign,
    Earlier,
    Current,
}

/// Match the exact family and classify the retained member's generation.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures erasure_member_generation_result(member, control, out)))]
pub fn erasure_member_generation(
    member: &GrantFamilyKey,
    control: &GrantFamilyKey,
) -> ErasureMemberGeneration {
    let generation = member.generation.get();
    let current = control.generation.get();
    if member.origin.as_str() != control.origin.as_str()
        || member.share_id.as_str() != control.share_id.as_str()
        || generation > current
    {
        ErasureMemberGeneration::Foreign
    } else if generation < current {
        ErasureMemberGeneration::Earlier
    } else {
        ErasureMemberGeneration::Current
    }
}

/// A scanned revocation operation must belong to the selected grant origin.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures erasure_operation_origin_result(operation, control, out)))]
pub fn erasure_operation_has_origin(operation: &RevocationKeyV1, control: &GrantFamilyKey) -> bool {
    operation.family.origin.as_str() == control.origin.as_str()
}

/// Require completion evidence for the exact member epoch and retained barrier request.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures erasure_barrier_result(member_epoch, operation_epoch, stored, expected, completed, out)))]
pub fn erasure_barrier_matches(
    member_epoch: Generation,
    operation_epoch: Generation,
    stored: Option<&BarrierRequestV1>,
    expected: &BarrierRequestV1,
    completed: bool,
) -> bool {
    completed
        && member_epoch.get() == operation_epoch.get()
        && match stored {
            Some(request) => same_barrier_request(request, expected),
            None => false,
        }
}

/// Exactly one effective operation must record the erased member.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures erasure_barrier_update_result(matched, out)))]
pub fn erasure_barrier_updated(matched: u64) -> bool {
    matched == 1
}

/// The transaction must delete the complete number of settled effects.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures erasure_effects_deleted_result(removed, expected, out)))]
pub fn erasure_effects_deleted(removed: u64, expected: u64) -> bool {
    removed == expected
}

/// Every selected record ID must be accounted for in the deletion result.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures erasure_ids_deleted_result(removed, count, out)))]
pub fn erasure_ids_deleted(removed: u64, count: usize) -> bool {
    erasure_effects_deleted(removed, count as u64)
}

/// A required barrier or closing operation must be in the scanned family IDs.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures erasure_operation_observed_result(required, operations@, out)))]
pub fn erasure_operation_observed(required: Option<&str>, operations: &[String]) -> bool {
    let Some(operation_id) = required else {
        return true;
    };
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= operations@.len(),
            required == Some(operation_id),
            forall |i: int| 0 <= i < index ==> (#[trigger] operations@[i])@ != operation_id@,
        decreases operations.len() - index
    ))]
    while index < operations.len() {
        if operations[index].as_str() == operation_id {
            proof! {
                assert(operations@[index as int]@ == operation_id@);
                assert(exists |i: int| 0 <= i < operations@.len()
                    && (#[trigger] operations@[i])@ == operation_id@);
                assert(erasure_operation_observed_result(required, operations@, true));
            }
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum DiscoveryKind {
    Agent,
    Sandbox,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DiscoveryScope<'a> {
    Organization(&'a SubjectId),
    Shared {
        recipient: &'a SubjectId,
        organizations: &'a [SubjectId],
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiscoverySource {
    Owner,
    SandboxShare,
    AgentShare,
}

// Rule — Owned inventory starts with the ownership evidence. A Sandbox
// inventory may only use Sandbox grants; without organizations, a shared
// Sandbox inventory has no sources. Agent grants may use accepted links.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures discovery_sources_result(kind, scope, out)))]
pub fn discovery_sources(kind: DiscoveryKind, scope: &DiscoveryScope<'_>) -> Vec<DiscoverySource> {
    let mut sources = Vec::new();
    match scope {
        DiscoveryScope::Organization(_) => sources.push(DiscoverySource::Owner),
        DiscoveryScope::Shared { organizations, .. } => {
            if matches!(kind, DiscoveryKind::Sandbox) && organizations.is_empty() {
                return sources;
            }
        }
    }
    sources.push(DiscoverySource::SandboxShare);
    if matches!(kind, DiscoveryKind::Agent) {
        sources.push(DiscoverySource::AgentShare);
    }
    sources
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DiscoveryFilter<'a> {
    Owner(&'a SubjectId),
    OrganizationShare {
        organization: &'a SubjectId,
        selector: &'static str,
        revoked: bool,
    },
    SharedAgent {
        recipient: &'a SubjectId,
        organizations: &'a [SubjectId],
        selector: &'static str,
        revoked: bool,
        direct_audiences: (&'static str, &'static str),
    },
    SharedSandbox {
        recipient: &'a SubjectId,
        organizations: &'a [SubjectId],
        selector: &'static str,
        revoked: bool,
    },
}

// Rule — Owned, organization-shared and recipient-shared candidates use
// different evidence. Only an Agent read considers accepted link audiences.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures discovery_filter_result(kind, scope, source, out)))]
pub fn discovery_filter<'a>(
    kind: DiscoveryKind,
    scope: &DiscoveryScope<'a>,
    source: DiscoverySource,
) -> Option<DiscoveryFilter<'a>> {
    let selector = match source {
        DiscoverySource::Owner => {
            return match scope {
                DiscoveryScope::Organization(organization) => {
                    Some(DiscoveryFilter::Owner(organization))
                }
                DiscoveryScope::Shared { .. } => None,
            };
        }
        DiscoverySource::SandboxShare => "sandbox",
        DiscoverySource::AgentShare => "agent",
    };
    Some(match scope {
        DiscoveryScope::Organization(organization) => DiscoveryFilter::OrganizationShare {
            organization,
            selector,
            revoked: false,
        },
        DiscoveryScope::Shared { recipient, organizations } => match kind {
            DiscoveryKind::Agent => DiscoveryFilter::SharedAgent {
                recipient,
                organizations,
                selector,
                revoked: false,
                direct_audiences: ("public", "users"),
            },
            DiscoveryKind::Sandbox => DiscoveryFilter::SharedSandbox {
                recipient,
                organizations,
                selector,
                revoked: false,
            },
        },
    })
}

// Rule — Owner evidence uses its own identity and grants use their selector.
// Sandbox evidence joins an Agent through its Sandbox relationship.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures discovery_join_result(kind, source, out)))]
pub fn discovery_join(
    kind: DiscoveryKind,
    source: DiscoverySource,
) -> (&'static str, &'static str, &'static str) {
    let local = if matches!(source, DiscoverySource::Owner) {
        "_id"
    } else {
        "selector_id"
    };
    let foreign =
        if matches!(kind, DiscoveryKind::Agent) && !matches!(source, DiscoverySource::AgentShare) {
            "sandbox_id"
        } else {
            "_id"
        };
    let row = match kind {
        DiscoveryKind::Agent => "agent",
        DiscoveryKind::Sandbox => "sandbox",
    };
    (local, foreign, row)
}

// Rule — Fetch one additional candidate to detect another page.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures discovery_lookahead_result(limit, out)))]
pub fn discovery_lookahead(limit: u16) -> i64 {
    (limit as i64) + 1
}

// Rule — A released personal Sandbox page can have one lookahead. Its query
// reads one more share than the maximum allowed, with 64 rows of batch slack.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures sandbox_fence_bounds_result(count, out)))]
pub fn sandbox_fence_bounds(count: usize) -> Option<(usize, i64, u32)> {
    if !inventory_fence_count_allowed(count) {
        return None;
    }
    let share_cap = inventory_share_scan_limit(count)?;
    let query_limit = (share_cap as i64) + 1;
    let batch_size = (share_cap + (count * 3) + 64) as u32;
    Some((share_cap, query_limit, batch_size))
}

/// A personal inventory fence can include the page and one lookahead.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures inventory_fence_count_result(count, out)))]
pub fn inventory_fence_count_allowed(count: usize) -> bool {
    count <= (cma_types::MAX_PAGE_SIZE as usize) + 1
}

/// The Sandbox fence may read every share within the cohort cap.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures sandbox_fence_share_count_result(count, rows, out)))]
pub fn sandbox_fence_shares_allowed(count: usize, rows: usize) -> bool {
    match inventory_share_scan_limit(count) {
        Some(cap) => rows <= cap,
        None => false,
    }
}

/// An observation refuses as soon as the share query fills its lookahead.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures observation_share_count_result(count, rows, out)))]
pub fn observation_shares_allowed(count: usize, rows: usize) -> bool {
    match inventory_share_scan_limit(count) {
        Some(cap) => rows < cap,
        None => false,
    }
}

/// No individual resource snapshot may carry more than its active share cap.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures active_share_count_result(rows, out)))]
pub fn active_shares_allowed(rows: usize) -> bool {
    rows <= MAX_ACTIVE_RESOURCE_SHARES
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ParentInventoryRows {
    Ancestry,
    Shares,
}

/// Fixed ancestry rows and buffered parent share rows have different caps.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures parent_inventory_rows_result(source, rows, out)))]
pub fn parent_inventory_rows_allowed(source: ParentInventoryRows, rows: usize) -> bool {
    match source {
        ParentInventoryRows::Ancestry => rows <= ANCESTRY_ROWS,
        ParentInventoryRows::Shares => rows <= MAX_ACTIVE_RESOURCE_SHARES + 1,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ObservationCohort {
    Empty,
    OverCapacity,
    Read,
}

// Rule — A fresh observation reads at most 100 input Agents, including any
// repeated IDs. An empty request can return without consulting the store.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures observation_cohort_result(count, out)))]
pub fn observation_cohort(count: usize) -> ObservationCohort {
    if count > 100 {
        ObservationCohort::OverCapacity
    } else if count == 0 {
        ObservationCohort::Empty
    } else {
        ObservationCohort::Read
    }
}

// Rule — Both observation queries share one 64 MiB byte budget.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures observation_budget_result(bytes, row, out)))]
pub fn observation_budget(bytes: usize, row: usize) -> Option<usize> {
    let cap = 64 * 1024 * 1024;
    if bytes > cap || row > cap - bytes {
        None
    } else {
        Some(bytes + row)
    }
}

// Rule — Read up to one row beyond the active-share limit for each selected Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures inventory_share_scan_result(count, out)))]
pub fn inventory_share_scan_limit(count: usize) -> Option<usize> {
    count.checked_mul(MAX_ACTIVE_RESOURCE_SHARES + 1)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ANCESTRY_ROWS: usize = 6;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotRoot {
    Agent,
    Worktree,
    Workspace,
    Sandbox,
}

pub type LineageRevision<'a> = (&'a str, u64);
pub type LineageFenceRows<'a> = [(SnapshotRoot, Option<LineageRevision<'a>>); 4];

/// Fence captured ancestry from the Sandbox down to the Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures lineage_fence_rows_result(sandbox, workspace, worktree, agent, out@)))]
pub fn lineage_fence_rows<'a>(
    sandbox: LineageRevision<'a>,
    workspace: Option<LineageRevision<'a>>,
    worktree: Option<LineageRevision<'a>>,
    agent: Option<LineageRevision<'a>>,
) -> LineageFenceRows<'a> {
    [
        (SnapshotRoot::Sandbox, Some(sandbox)),
        (SnapshotRoot::Workspace, workspace),
        (SnapshotRoot::Worktree, worktree),
        (SnapshotRoot::Agent, agent),
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LineageFenceSchema {
    Current(i64),
    Agent([i64; 2]),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LineageFenceRevision {
    pub revision: i64,
    pub schema: LineageFenceSchema,
}

/// The guard uses a signed BSON revision and admits the segmented Agent schema.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures lineage_fence_revision_result(revision, schema_version, agent_collection, out)))]
pub fn lineage_fence_revision(
    revision: u64,
    schema_version: i64,
    agent_collection: bool,
) -> Option<LineageFenceRevision> {
    if revision > i64::MAX as u64 {
        return None;
    }
    let schema = if agent_collection {
        LineageFenceSchema::Agent([schema_version, 2])
    } else {
        LineageFenceSchema::Current(schema_version)
    };
    Some(LineageFenceRevision {
        revision: revision as i64,
        schema,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SnapshotRoute<'a> {
    pub root: SnapshotRoot,
    pub id: &'a str,
    pub root_field: &'static str,
    pub join_worktree: bool,
    pub join_workspace: bool,
    pub join_sandbox: bool,
    pub join_assigned: bool,
}

// Rule — Start with the requested resource and fetch exactly its ancestry.
// A Worktree also fetches its currently assigned Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures snapshot_route_result(target, out)))]
pub fn snapshot_route(target: &ResourceTarget) -> SnapshotRoute<'_> {
    use SnapshotRoot::*;
    let (root, id, root_field) = match target {
        ResourceTarget::Agent { agent_id } => (Agent, agent_id.as_str(), "agent"),
        ResourceTarget::Worktree { worktree_id } => (Worktree, worktree_id.as_str(), "worktree"),
        ResourceTarget::Workspace { workspace_id } => {
            (Workspace, workspace_id.as_str(), "workspace")
        }
        ResourceTarget::Sandbox { sandbox_id } => (Sandbox, sandbox_id.as_str(), "sandbox"),
    };
    SnapshotRoute {
        root,
        id,
        root_field,
        join_worktree: matches!(root, Agent),
        join_workspace: matches!(root, Agent | Worktree),
        join_sandbox: !matches!(root, Sandbox),
        join_assigned: matches!(root, Worktree),
    }
}

// Rule — Keep fixed ancestry and optional receipt rows separate from shares.
// One extra share row exposes an over-capacity record to the reader.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures snapshot_row_limits(receipt, out)))]
pub fn snapshot_row_bounds(receipt: bool) -> (usize, usize) {
    let fixed = ANCESTRY_ROWS + if receipt { 1 } else { 0 };
    (fixed, fixed + MAX_ACTIVE_RESOURCE_SHARES + 1)
}

/// The combined query can retain all fixed rows and the share lookahead.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures snapshot_query_rows_result(receipt, rows, out)))]
pub fn snapshot_query_rows_allowed(receipt: bool, rows: usize) -> bool {
    let (_, maximum) = snapshot_row_bounds(receipt);
    rows <= maximum
}

/// A nonempty snapshot must include every ancestry row and any requested receipt slot.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures snapshot_fixed_rows_result(receipt, rows, out)))]
pub fn snapshot_fixed_rows_present(receipt: bool, rows: usize) -> bool {
    let (fixed, _) = snapshot_row_bounds(receipt);
    rows >= fixed
}

/// Exact layout of the retained fixed ancestry and optional command receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotRowLayout {
    NotFound,
    Corrupt,
    Rows {
        receipt_index: Option<usize>,
        share_start: usize,
    },
}

// Rule — Empty is missing; a nonempty result must contain all fixed rows.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures snapshot_row_layout_result(command, rows, out)))]
pub fn snapshot_row_layout(
    command: Option<&cma_types::ids::AgentCommandId>,
    rows: usize,
) -> SnapshotRowLayout {
    if rows == 0 {
        return SnapshotRowLayout::NotFound;
    }
    if !snapshot_fixed_rows_present(command.is_some(), rows) {
        return SnapshotRowLayout::Corrupt;
    }
    let (share_start, _) = snapshot_row_bounds(command.is_some());
    SnapshotRowLayout::Rows {
        receipt_index: if command.is_some() {
            Some(ANCESTRY_ROWS)
        } else {
            None
        },
        share_start,
    }
}

/// A missing or incomplete result cannot establish resource ancestry.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotAncestryError {
    NotFound,
    Corrupt,
}

/// The original ancestry rows that the snapshot decoder may read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub struct SnapshotAncestry<'a, T> {
    pub agent: Option<&'a T>,
    pub worktree: Option<&'a T>,
    pub workspace: Option<&'a T>,
    pub sandbox: &'a T,
    pub assigned: &'a T,
    pub policy: &'a T,
}

/// Select the original fixed rows to decode for the requested resource.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures snapshot_ancestry_result(target, rows@, out)))]
pub fn snapshot_ancestry<'a, T>(
    target: &ResourceTarget,
    rows: &'a [T],
) -> Result<SnapshotAncestry<'a, T>, SnapshotAncestryError> {
    if rows.is_empty() {
        return Err(SnapshotAncestryError::NotFound);
    }
    if rows.len() != ANCESTRY_ROWS {
        return Err(SnapshotAncestryError::Corrupt);
    }
    let agent = match target {
        ResourceTarget::Agent { .. } => Some(&rows[0]),
        _ => None,
    };
    let worktree = match target {
        ResourceTarget::Agent { .. } | ResourceTarget::Worktree { .. } => Some(&rows[1]),
        _ => None,
    };
    let workspace = match target {
        ResourceTarget::Sandbox { .. } => None,
        _ => Some(&rows[2]),
    };
    Ok(SnapshotAncestry {
        agent,
        worktree,
        workspace,
        sandbox: &rows[3],
        assigned: &rows[4],
        policy: &rows[5],
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_FAMILY_MEMBERS: u32 = 64;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_MEMBER_EFFECTS: u32 = 128;

// Rule — A frozen revocation may retain up to 64 members.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures revocation_member_bound(count, out)))]
pub fn revocation_members_supported(count: u32) -> bool {
    count <= MAX_FAMILY_MEMBERS
}

// Rule — One retained member may contribute up to 128 effects.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures revocation_effect_bound(count, out)))]
pub fn revocation_effects_supported(count: u32) -> bool {
    count <= MAX_MEMBER_EFFECTS
}

// Rule — Only a confirmed commit or recorded rejection is terminal.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures revocation_terminal_outcome(outcome, out)))]
pub fn revocation_effect_terminal(outcome: Option<EffectOutcome>) -> bool {
    matches!(
        outcome,
        Some(EffectOutcome::CommitConfirmed | EffectOutcome::Rejected)
    )
}

// Rule — A malformed request identity has no current operation authority.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures revocation_decoded_id(decoded, out)))]
pub fn decoded_revocation_id<T, E>(decoded: Result<T, E>) -> Result<T, ExecutionError> {
    match decoded {
        Ok(id) => Ok(id),
        Err(_) => Err(ExecutionError::AuthorityChanged),
    }
}

// Rule — A ledger operation for another identity cannot supply status.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures revocation_matching_id(requested, observed, out)))]
pub fn require_revocation_id(requested: &str, observed: &str) -> Result<(), ExecutionError> {
    if requested == observed {
        Ok(())
    } else {
        Err(ExecutionError::EvidenceMismatch)
    }
}

// Rule — Advance once for the next effect and retain exactly the count of
// unresolved effects in the observed prefix.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RevocationEffectIdentity<'a> {
    pub registration: &'a Digest,
    pub grant: &'a ExecutionBasisV1,
    pub execution: &'a ExecutionKey,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RevocationMemberIdentity<'a> {
    pub registration: &'a Digest,
    pub basis: &'a ExecutionBasisV1,
    pub member: &'a MemberKey,
    pub effect_count: u32,
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => requires unresolved <= after, ensures retained_effect(effect, member, sequence, after, outcome, unresolved, out)))]
pub fn revocation_effect(
    effect: RevocationEffectIdentity<'_>,
    member: RevocationMemberIdentity<'_>,
    sequence: u64,
    after: u32,
    outcome: Option<EffectOutcome>,
    unresolved: u32,
) -> Option<(u32, u32)> {
    if after >= member.effect_count {
        return None;
    }
    let next = after + 1;
    let execution_matches = match member.member {
        MemberKey::Execution { execution } => {
            effect.execution.command_id.as_str() == execution.command_id.as_str()
                && effect.execution.command_fingerprint.as_str()
                    == execution.command_fingerprint.as_str()
                && effect.execution.dispatch_sequence.get() == execution.dispatch_sequence.get()
                && effect.execution.prompt_id.as_str() == execution.prompt_id.as_str()
                && effect.execution.turn_id.as_str() == execution.turn_id.as_str()
                && effect.execution.agent_id.as_str() == execution.agent_id.as_str()
                && effect.execution.receiver.same_receiver(&execution.receiver)
                && effect.execution.attempt.get() == execution.attempt.get()
        }
        MemberKey::Release { .. } => false,
    };
    if sequence != u64::from(next)
        || effect.registration.as_str() != member.registration.as_str()
        || matching_release_basis(effect.grant, member.basis).is_err()
        || !execution_matches
    {
        return None;
    }
    let outstanding = unresolved + if revocation_effect_terminal(outcome) { 0 } else { 1 };
    Some((next, outstanding))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevocationRefresh {
    Mismatch,
    Reuse,
    Retry,
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures frozen_revocation_metadata_matches(previous, current, out)))]
pub fn same_frozen_revocation<I>(
    previous: &FrozenRevocation<'_, I>,
    current: &FrozenRevocation<'_, I>,
) -> bool {
    let previous_key = previous.key;
    let current_key = current.key;
    previous_key.operation_id.as_str() == current_key.operation_id.as_str()
        && previous_key.family.origin.as_str() == current_key.family.origin.as_str()
        && previous_key.family.share_id.as_str() == current_key.family.share_id.as_str()
        && previous_key.family.generation.get() == current_key.family.generation.get()
        && previous_key.watermark.get() == current_key.watermark.get()
        && previous.epoch.get() == current.epoch.get()
        && previous.members == current.members
        && previous.frozen_at_unix_ms == current.frozen_at_unix_ms
        && previous.deadline_unix_ms == current.deadline_unix_ms
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures erased_ordinals_preserved(previous@, current@, out)))]
pub fn preserves_erased_ordinals(previous: &[u32], current: &[u32]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= previous@.len(),
            forall |i: int| 0 <= i < index ==> current@.contains(#[trigger] previous@[i]),
        decreases previous.len() - index
    ))]
    while index < previous.len() {
        if !current.contains(&previous[index]) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures refresh_action(previous@, current@, out)))]
pub fn revocation_refresh(previous: &[u32], current: &[u32]) -> RevocationRefresh {
    if !preserves_erased_ordinals(previous, current) {
        RevocationRefresh::Mismatch
    } else if preserves_erased_ordinals(current, previous) {
        RevocationRefresh::Reuse
    } else {
        RevocationRefresh::Retry
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RevocationRead<T, O> {
    Reuse(T),
    Retry(O),
}

// Rule — Authority read refusal wins over any evidence result. Expose the
// exact projection only for an unchanged operation, and retry the newly read
// operation only when the comparison permits it.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures revocation_read_result(projected, current, mismatch, out)))]
pub fn revocation_read<T, O, E>(
    projected: Result<T, E>,
    current: Result<(O, RevocationRefresh), E>,
    mismatch: E,
) -> Result<RevocationRead<T, O>, E> {
    match current? {
        (_, RevocationRefresh::Mismatch) => Err(mismatch),
        (operation, RevocationRefresh::Retry) => Ok(RevocationRead::Retry(operation)),
        (_, RevocationRefresh::Reuse) => {
            let projection = projected?;
            Ok(RevocationRead::Reuse(projection))
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures persisted_millis(millis, out)))]
pub fn persisted_unix_millis(millis: u128) -> Option<u64> {
    if millis <= i64::MAX as u128 {
        Some(millis as u64)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures eligible_home_edit(owner, current_link, out)))]
pub fn home_edit(owner: bool, current_link: bool) -> Result<(), AccessError> {
    if owner || current_link {
        Ok(())
    } else {
        Err(AccessError::Forbidden)
    }
}

// Rule — The owner's home mutation gate is the sharing management grant.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures home_owner_grant(out)))]
pub fn home_owner_capability() -> ResourceCapability {
    ResourceCapability::ManageSharing
}

// Rule — The grant must retain both this link's identifier and this revision.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures retained_home_revision(revisions@, id, revision, out)))]
pub fn retains_share_revision(revisions: &[(String, u64)], id: &str, revision: u64) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= revisions@.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] revisions@[i]).0@ != id@ || revisions@[i].1 != revision,
        decreases revisions.len() - index
    ))]
    while index < revisions.len() {
        let (retained_id, retained_revision) = &revisions[index];
        if retained_id.as_str() == id && *retained_revision == revision {
            return true;
        }
        index += 1;
    }
    false
}

// Rule — A recipient must appear on the retained link's accepted subject list.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures accepted_home_subject_result(accepted, subject, out)))]
pub fn accepted_home_subject(accepted: Option<&[SubjectId]>, subject: &SubjectId) -> bool {
    let Some(subjects) = accepted else {
        return false;
    };
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= subjects@.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] subjects@[i]).0@ != subject.0@,
        decreases subjects.len() - index
    ))]
    while index < subjects.len() && !same_subject(&subjects[index], subject) {
        index += 1;
    }
    index < subjects.len()
}

// Rule — A current home-edit share must still be a live ViewWrite link at
// the exact authorized revision and contain the explicit recipient.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures home_link_evidence(mode, live, retained_revision, accepted, out)))]
pub fn home_link(mode: ShareMode, live: bool, retained_revision: bool, accepted: bool) -> bool {
    matches!(mode, ShareMode::ViewWrite) && live && retained_revision && accepted
}

// Rule — A share-dependent action requires a witness anywhere in the
// supplied share list.
#[cfg_attr(verus_keep_ghost, verus_spec(out => requires share_observations(count, accepts), ensures out == share_witness(count, accepts)))]
pub fn has_share_evidence(count: usize, accepts: impl Fn(usize) -> bool) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= count,
            share_observations(count, accepts),
            !share_witness(index, accepts),
        decreases count - index
    ))]
    while index < count {
        if accepts(index) {
            return true;
        }
        index += 1;
    }
    false
}

// Rule — A local binding credential grants only the binding permission and
// must act as the exact caller with no delegation.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures accepted_binding_credential(source, issuer, first, second, actor, caller, out)))]
pub fn binding_credential<T>(
    source: &CredentialSource<T>,
    issuer: &str,
    first: Option<Capability>,
    second: Option<Capability>,
    actor: &ResourceActor,
    caller: &str,
) -> bool {
    matches!(source, CredentialSource::Binding)
        && issuer == "binding:local"
        && matches!(first, Some(Capability::UseBindingConversations))
        && second.is_none()
        && match actor {
            ResourceActor::Api {
                subject,
                delegation_id: None,
            } => subject.as_str() == caller,
            _ => false,
        }
}

// Rule — An ordinary binding can resolve only an Agent. Its grant never
// revives the parent Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures ordinary_binding_target(target, out)))]
pub fn binding_target(target: &ResourceTarget) -> Option<(&AgentId, bool)> {
    match target {
        ResourceTarget::Agent { agent_id } => Some((agent_id, false)),
        _ => None,
    }
}

// Rule — A capacity recovery preflight checks operation authority on the
// requested Agent before reading its recovery metadata.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures capacity_preflight_target(agent_id, out)))]
pub fn preflight_target<T>(
    agent_id: AgentId,
) -> (ResourceTarget, ResourceCapability, AccessPurpose<T>) {
    (
        ResourceTarget::Agent { agent_id },
        ResourceCapability::OperateAgent,
        AccessPurpose::Read,
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures exact_binding_lineage(actual, expected, out)))]
pub fn binding_lineage(actual: &BindingLineage<'_>, expected: &BindingLineage<'_>) -> bool {
    let owner_matches = match (actual.owner, expected.owner) {
        (ResourceOwner::Person { subject: a }, ResourceOwner::Person { subject: b })
        | (ResourceOwner::Organization { subject: a }, ResourceOwner::Organization { subject: b }) => {
            same_subject(a, b)
        }
        _ => false,
    };
    owner_matches
        && actual.sandbox.as_str() == expected.sandbox.as_str()
        && actual.workspace.as_str() == expected.workspace.as_str()
        && actual.worktree.as_str() == expected.worktree.as_str()
        && actual.agent.as_str() == expected.agent.as_str()
        && same_subject(actual.agent_owner, expected.agent_owner)
}

/// Both trusted callers must name the same subject and hold the same grants.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures exact_binding_caller(requested, observed, requested_grants@, observed_grants@, out)))]
pub fn same_binding_caller(
    requested: &SubjectId,
    observed: &SubjectId,
    requested_grants: &[Capability],
    observed_grants: &[Capability],
) -> bool {
    if !same_subject(requested, observed) || requested_grants.len() != observed_grants.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            requested.0@ == observed.0@,
            index <= requested_grants@.len(),
            requested_grants@.len() == observed_grants@.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] requested_grants@[i] == observed_grants@[i],
        decreases requested_grants.len() - index
    ))]
    while index < requested_grants.len() {
        if requested_grants[index] != observed_grants[index] {
            return false;
        }
        index += 1;
    }
    proof! {
        assert(requested_grants@ =~= observed_grants@);
    }
    true
}

// Rule — Only matching lineage may advance the same snapshot and proof.
// A read refusal takes precedence over the hidden-resource refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(out => requires evidence is Ok && !evidence->Ok_0 ==> one_access_answer(hidden), ensures binding_lineage_result(evidence, snapshot, binding, hidden, out)))]
pub fn confirm_binding_lineage<S, P, E>(
    evidence: Result<bool, E>,
    snapshot: S,
    binding: P,
    hidden: impl FnOnce() -> E,
) -> Result<(S, P), E> {
    if !evidence? {
        return Err(hidden());
    }
    Ok((snapshot, binding))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeferredStandingRefusal {
    Erasing,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures deferred_standing_result(outcome, out)))]
pub fn require_standing<T, E>(
    outcome: Result<Option<T>, E>,
) -> Result<(), DeferredStandingRefusal> {
    match outcome {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(DeferredStandingRefusal::Erasing),
        Err(_) => Err(DeferredStandingRefusal::Unavailable),
    }
}

// Rule — Only a matching claimed opening can refuse; when claimed its exact standing result controls.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures claimed_standing_result(outcome, out)))]
pub fn require_claimed_standing<T, E>(
    outcome: Option<Result<Option<T>, E>>,
) -> Result<(), DeferredStandingRefusal> {
    match outcome {
        None => Ok(()),
        Some(result) => require_standing(result),
    }
}

// Rule — Only a successful non-erasing result permits an opening for the
// supplied source and subject. A source refusal keeps its original error.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures opening_availability(erasing, custody, out)))]
pub fn opening_available<T, E>(erasing: Result<bool, E>, custody: T) -> Result<Option<T>, E> {
    match erasing {
        Ok(false) => Ok(Some(custody)),
        Ok(true) => Ok(None),
        Err(error) => Err(error),
    }
}

// Rule — Preserve the standing source result and use the unavailable error only for a failed join.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures joined_opening_result(joined, unavailable, out)))]
pub fn joined_opening<T, E, J>(joined: Result<Result<T, E>, J>, unavailable: E) -> Result<T, E> {
    match joined {
        Ok(result) => result,
        Err(_) => Err(unavailable),
    }
}

// Rule — Publish the original opening only when the source returned a successful opening.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures opening_publication_result(outcome, out)))]
pub fn opening_to_publish<T, E>(outcome: &Result<Option<T>, E>) -> Option<&T> {
    match outcome {
        Ok(Some(opening)) => Some(opening),
        _ => None,
    }
}

// Rule — Independent authority has no revalidation deadline. Other authority retains the exact supplied deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures capability_revalidation_deadline(independent, deadline, out)))]
pub fn revalidation_deadline<T>(independent: bool, deadline: Option<T>) -> Option<T> {
    if independent {
        None
    } else {
        deadline
    }
}

// Rule — Expose every stored observation in insertion order.
#[allow(clippy::ptr_arg)] // The contract checks the conversion from Vec to slice.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures observation_order(observations@, out@)))]
pub fn ordered_observations<T>(observations: &Vec<T>) -> &[T] {
    observations.as_slice()
}

// Rule — An independent source contributes one observation only when it
// supplies at least one capability.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures independent_observation(capabilities, basis, out)))]
pub fn observe_independent<C, B>(capabilities: Vec<C>, basis: B) -> Option<(Vec<C>, B)> {
    if capabilities.is_empty() {
        None
    } else {
        Some((capabilities, basis))
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BindingOpeningRefusal {
    Hidden,
    Unavailable,
}

// Rule — Only valid Agent custody can reveal whether its binding authority is unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures binding_opening_result(custody, agent, authority, out)))]
pub fn binding_opening<A, B>(
    custody: bool,
    agent: Option<A>,
    authority: Option<B>,
) -> Result<(A, B), BindingOpeningRefusal> {
    if !custody {
        return Err(BindingOpeningRefusal::Hidden);
    }
    let Some(agent) = agent else {
        return Err(BindingOpeningRefusal::Hidden);
    };
    let Some(authority) = authority else {
        return Err(BindingOpeningRefusal::Unavailable);
    };
    Ok((agent, authority))
}

// Rule — Return the exact authenticated session only for the same caller.
#[cfg_attr(verus_keep_ghost, verus_spec(out => requires binding_session_answer(candidate, caller_matches), ensures binding_session_result(candidate, caller_matches, out)))]
pub fn matching_binding_session<'a, T>(
    candidate: Option<&'a T>,
    caller_matches: impl FnOnce(&'a T) -> bool,
) -> Option<&'a T> {
    let session = candidate?;
    if caller_matches(session) {
        Some(session)
    } else {
        None
    }
}

// Rule — Trigger principal validation uses its exact publisher subject.
// Other attributions must establish a structurally valid ordinary subject.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures principal_actor_identity(actor, caller, out)))]
pub fn principal_actor_matches(actor: &ResourceActor, caller: &SubjectId) -> bool {
    let subject = match actor {
        ResourceActor::Trigger { subject, .. } => Some(subject),
        _ => actor.ordinary_subject(),
    };
    match subject {
        Some(subject) => subject.as_str() == caller.as_str(),
        None => false,
    }
}

// Rule — Delegation custody can come only from the attributed API grant.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures actor_delegation_identity(actor, out)))]
pub fn actor_delegation(actor: &ResourceActor) -> Option<&str> {
    match actor {
        ResourceActor::Api {
            delegation_id: Some(grant),
            ..
        } => Some(grant.as_str()),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures retained_principal(request_window, credential, caller, actor, out)))]
pub fn principal_identity(
    request_window: Option<(i128, i128)>,
    credential: &CredentialContext,
    caller: &SubjectId,
    actor: &ResourceActor,
) -> bool {
    if matches!(request_window, Some((observed, expires)) if observed >= expires) {
        return false;
    }
    credential.validate().is_ok()
        && same_subject(caller, &credential.subject)
        && principal_actor_matches(actor, caller)
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures delegated_principal(actor_grant, matching_custody, delegated_custody, out)))]
pub fn delegation_allowed(
    actor_grant: bool,
    matching_custody: bool,
    delegated_custody: bool,
) -> bool {
    if actor_grant {
        matching_custody
    } else {
        !delegated_custody
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DelegationCustody {
    pub actor_grant: bool,
    pub matching_custody: bool,
    pub delegated_custody: bool,
}

// Rule — A recorded API grant can corroborate only delegated custody with
// the same admitted grant identity.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures actor_grant_custody(source, actor_grant, out)))]
pub fn delegation_custody<T>(
    source: &CredentialSource<T>,
    actor_grant: Option<&CredentialSource<T>>,
) -> DelegationCustody {
    let matching_custody = match (source, actor_grant) {
        (
            CredentialSource::Delegated {
                grant_digest: admitted,
            },
            Some(CredentialSource::Delegated {
                grant_digest: attributed,
            }),
        ) => {
            let mut index = 0;
            #[cfg_attr(verus_keep_ghost, verus_spec(
                invariant
                    index <= 32,
                    forall |i: int| 0 <= i < index ==> #[trigger] admitted@[i] == attributed@[i],
                decreases 32 - index
            ))]
            while index < 32 && admitted[index] == attributed[index] {
                index += 1;
            }
            index == 32
        }
        _ => false,
    };
    DelegationCustody {
        actor_grant: actor_grant.is_some(),
        matching_custody,
        delegated_custody: matches!(source, CredentialSource::Delegated { .. }),
    }
}

// Rule — Establish the principal before consulting delegation custody.
#[cfg_attr(verus_keep_ghost, verus_spec(out => requires identity ==> one_access_answer(observe_delegation), ensures principal_custody(identity, observe_delegation, out)))]
pub fn authorize_principal(
    identity: bool,
    observe_delegation: impl FnOnce() -> DelegationCustody,
) -> bool {
    if !identity {
        return false;
    }
    let custody = observe_delegation();
    delegation_allowed(
        custody.actor_grant,
        custody.matching_custody,
        custody.delegated_custody,
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures request_bound_authority(purpose, now, expires_at, out)))]
pub fn short_read_allowed<T>(purpose: AccessPurpose<T>, now: i128, expires_at: i128) -> bool {
    matches!(purpose, AccessPurpose::Read) && now < expires_at
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CapabilityGrant {
    pub view_details: bool,
    pub view_history: bool,
    pub view_artifacts: bool,
    pub view_files: bool,
    pub interact: bool,
    pub resolve_approval: bool,
    pub operate_agent: bool,
    pub manage_sandbox: bool,
    pub manage_bridge: bool,
    pub manage_sharing: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AuthorityOpening {
    Personal(CapabilityGrant),
    Scoped {
        independent: CapabilityGrant,
        read_grants: bool,
    },
}

// Rule — Personal ownership takes precedence. Otherwise keep the independent
// operator profile, and inspect membership and sharing only with own-use authority.
#[cfg_attr(verus_keep_ghost, verus_spec(out => requires !(same_owner && use_own) ==> one_access_answer(operator), ensures authority_opening_result(same_owner, use_own, operator, out)))]
pub fn authority_opening(
    same_owner: bool,
    use_own: bool,
    operator: impl FnOnce() -> CapabilityGrant,
) -> AuthorityOpening {
    if grants_personal_owner(same_owner, use_own) {
        return AuthorityOpening::Personal(owner_grant());
    }
    AuthorityOpening::Scoped {
        independent: operator(),
        read_grants: use_own,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const NO_GRANT: CapabilityGrant = CapabilityGrant {
    view_details: false,
    view_history: false,
    view_artifacts: false,
    view_files: false,
    interact: false,
    resolve_approval: false,
    operate_agent: false,
    manage_sandbox: false,
    manage_bridge: false,
    manage_sharing: false,
};

// Rule — Select the actual public capability for each granted field in
// declaration order.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures selected_grant_keys(grant, out@)))]
pub fn grant_keys(grant: CapabilityGrant) -> [Option<ResourceCapability>; 10] {
    [
        selected_key(grant.view_details, ResourceCapability::ViewDetails),
        selected_key(grant.view_history, ResourceCapability::ViewHistory),
        selected_key(grant.view_artifacts, ResourceCapability::ViewArtifacts),
        selected_key(grant.view_files, ResourceCapability::ViewFiles),
        selected_key(grant.interact, ResourceCapability::Interact),
        selected_key(grant.resolve_approval, ResourceCapability::ResolveApproval),
        selected_key(grant.operate_agent, ResourceCapability::OperateAgent),
        selected_key(grant.manage_sandbox, ResourceCapability::ManageSandbox),
        selected_key(grant.manage_bridge, ResourceCapability::ManageBridge),
        selected_key(grant.manage_sharing, ResourceCapability::ManageSharing),
    ]
}

// Rule — Retain the exact key when the grant is present.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures selected_key_rule(granted, key, out)))]
pub fn selected_key<T>(granted: bool, key: T) -> Option<T> {
    if granted {
        Some(key)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CheckedPolicyShare<'a> {
    pub share: &'a ResourceShare,
    pub recipient: ShareRecipient<&'a SubjectId>,
    pub membership_organization: Option<&'a SubjectId>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ShareContribution<'a> {
    pub share: &'a ResourceShare,
    pub grant: CapabilityGrant,
}

/// Combine the eligible grants and retain each contributing share's exact revision in order.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures ordered_share_fold(initial, contributions@, out.0, out.1@)))]
pub fn fold_share_grants(
    initial: CapabilityGrant,
    contributions: &[Option<ShareContribution<'_>>],
) -> (CapabilityGrant, Vec<(String, u64)>) {
    let mut grants = initial;
    let mut revisions = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= contributions@.len(),
            ordered_share_fold(initial, contributions@.take(index as int), grants, revisions@),
        decreases contributions.len() - index
    ))]
    while index < contributions.len() {
        proof! {
            assert(contributions@.take(index as int + 1).drop_last() =~= contributions@.take(index as int));
            assert(contributions@.take(index as int + 1).last() == contributions@[index as int]);
        }
        proof! {
            reveal_with_fuel(share_revision_sequence, 2);
            reveal_with_fuel(combined_share_grants, 2);
        }
        if let Some(contribution) = contributions[index] {
            grants = extend_grant(grants, contribution.grant);
            revisions.push((
                contribution.share.id.as_str().to_string(),
                contribution.share.revision,
            ));
        }
        index += 1;
    }
    proof! {
        assert(contributions@.take(index as int) =~= contributions@);
    }
    (grants, revisions)
}

/// Audit the exact share identity and resource selector that contributed authority.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures observed_share_fields(share, out)))]
pub fn observe_share(share: &ResourceShare) -> ResourceGrantObservation {
    let selector = match &share.selector {
        ResourceSelector::Agent { agent_id } => ResourceSelector::Agent {
            agent_id: AgentId(agent_id.as_str().to_string()),
        },
        ResourceSelector::Sandbox { sandbox_id } => ResourceSelector::Sandbox {
            sandbox_id: SandboxId(sandbox_id.as_str().to_string()),
        },
    };
    ResourceGrantObservation {
        id: share.id.as_str().to_string(),
        revision: share.revision,
        mode: share.mode,
        selector,
    }
}

/// Attach exact live provider evidence to its grant, with share identity when delegated.
#[allow(clippy::manual_map)] // The explicit match exposes the retained share to Verus.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures membership_audit_fields(credential, organization, role, times, share, capabilities@, out)))]
pub fn observe_provider_grant(
    credential: &CredentialContext,
    organization: &SubjectId,
    role: OrganizationRole,
    times: (&str, &str),
    share: Option<&ResourceShare>,
    capabilities: Vec<ResourceCapability>,
) -> ResourceAuthorityObservation {
    let share = match share {
        Some(share) => Some(observe_share(share)),
        None => None,
    };
    ResourceAuthorityObservation {
        capabilities,
        basis: ResourceAuthorizationBasis::Organization {
            issuer: credential.issuer.as_str().to_string(),
            organization: SubjectId(organization.as_str().to_string()),
            role,
            observed_at: times.0.to_string(),
            expires_at: times.1.to_string(),
            share,
        },
    }
}

/// Record direct link authority under the exact accepted subject and share.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures direct_audit_fields(subject, share, capabilities@, out)))]
pub fn observe_direct_grant(
    subject: &SubjectId,
    share: &ResourceShare,
    capabilities: Vec<ResourceCapability>,
) -> ResourceAuthorityObservation {
    ResourceAuthorityObservation {
        capabilities,
        basis: ResourceAuthorizationBasis::ShareRecipient {
            subject: SubjectId(subject.as_str().to_string()),
            share: observe_share(share),
        },
    }
}

// Rule — A grant from either source contributes each capability independently.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures grant_union(retained, incoming, out)))]
pub fn extend_grant(retained: CapabilityGrant, incoming: CapabilityGrant) -> CapabilityGrant {
    CapabilityGrant {
        view_details: retained.view_details || incoming.view_details,
        view_history: retained.view_history || incoming.view_history,
        view_artifacts: retained.view_artifacts || incoming.view_artifacts,
        view_files: retained.view_files || incoming.view_files,
        interact: retained.interact || incoming.interact,
        resolve_approval: retained.resolve_approval || incoming.resolve_approval,
        operate_agent: retained.operate_agent || incoming.operate_agent,
        manage_sandbox: retained.manage_sandbox || incoming.manage_sandbox,
        manage_bridge: retained.manage_bridge || incoming.manage_bridge,
        manage_sharing: retained.manage_sharing || incoming.manage_sharing,
    }
}

// Rule — Short reads can retain details and history only.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures short_read_retention(out)))]
pub fn short_read_grant() -> CapabilityGrant {
    CapabilityGrant {
        view_details: true,
        view_history: true,
        ..NO_GRANT
    }
}

// Rule — A short read can retain live details and history only when the
// underlying authority already has them.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures short_read_projection(retained, out)))]
pub fn retain_short_read(retained: CapabilityGrant) -> (CapabilityGrant, CapabilityGrant) {
    (
        CapabilityGrant {
            view_details: retained.view_details,
            view_history: retained.view_history,
            ..short_read_grant()
        },
        NO_GRANT,
    )
}

// Rule — Guild launch delegates exactly the supplied capability.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures guild_launch_authority(capability, out)))]
pub fn guild_launch_grants(capability: ResourceCapability) -> ([ResourceCapability; 1], bool) {
    ([capability], true)
}

// Rule — Viewing gives detail, history and artifact reads and the authorized file access.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures view_grant_result(files, out)))]
pub fn view_grant(files: bool) -> CapabilityGrant {
    CapabilityGrant {
        view_details: true,
        view_history: true,
        view_artifacts: true,
        view_files: files,
        ..NO_GRANT
    }
}

// Rule — Interaction grants conversation, approval and Agent operation authority only.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures interaction_grant_result(out)))]
pub fn interaction_grant() -> CapabilityGrant {
    CapabilityGrant {
        interact: true,
        resolve_approval: true,
        operate_agent: true,
        ..NO_GRANT
    }
}

// Rule — The owner gets all resource capabilities.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures owner_grant_result(out)))]
pub fn owner_grant() -> CapabilityGrant {
    CapabilityGrant {
        view_details: true,
        view_history: true,
        view_artifacts: true,
        view_files: true,
        interact: true,
        resolve_approval: true,
        operate_agent: true,
        manage_sandbox: true,
        manage_bridge: true,
        manage_sharing: true,
    }
}

// Rule — A binding for parent revival may manage its Sandbox. An Agent binding gets details, history, interaction and Agent operation.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures binding_grant_result(revive_parent, out)))]
pub fn binding_grant(revive_parent: bool) -> CapabilityGrant {
    if revive_parent {
        CapabilityGrant {
            manage_sandbox: true,
            ..NO_GRANT
        }
    } else {
        CapabilityGrant {
            view_details: true,
            view_history: true,
            interact: true,
            operate_agent: true,
            ..NO_GRANT
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrganizationShareGrant {
    ViewOnly,
    AgentInteraction,
    SandboxManagement,
}

// Rule — Only a valid, unrevoked share from the current owner can cover the
// requested resource or support an overlapping grant.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures active_share_result(valid, same_owner, unrevoked, covers, out)))]
pub fn active_share(valid: bool, same_owner: bool, unrevoked: bool, covers: bool) -> bool {
    valid && same_owner && unrevoked && covers
}

/// An active share names the same owner. A direct grant also covers the requested target.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures share_scope_result(owner, selector, scope, out)))]
pub fn share_scope_matches(
    owner: &ResourceOwner,
    selector: Option<&ResourceSelector>,
    scope: &ResourceScope,
) -> bool {
    let owner_matches = match (owner, &scope.owner) {
        (ResourceOwner::Person { subject: left }, ResourceOwner::Person { subject: right })
        | (ResourceOwner::Organization { subject: left }, ResourceOwner::Organization { subject: right }) => {
            same_subject(left, right)
        }
        _ => false,
    };
    owner_matches && match selector {
        Some(target) => target.covers(scope),
        None => true,
    }
}

// Rule — A narrow role grant can borrow isolation from an active whole-Sandbox
// role grant only for the same organization.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures sandbox_support_result(active, selector, sandbox, mode, granted_org, requested_org, out)))]
pub fn supports_narrow_share(
    active: bool,
    selector: &ResourceSelector,
    sandbox: &SandboxId,
    mode: ShareMode,
    granted_org: &SubjectId,
    requested_org: &SubjectId,
) -> bool {
    active
        && matches!(selector, ResourceSelector::Sandbox { sandbox_id }
            if sandbox_id.as_str() == sandbox.as_str())
        && matches!(mode, ShareMode::OrgRoles)
        && same_subject(granted_org, requested_org)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ShareRecipient<T> {
    Unaccepted,
    Link { organization: Option<T> },
    Organization(T),
}

// Rule — An Agent link requires consent. Its audience supplies the membership
// lookup, while a legacy organization share uses its own named recipient.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures selected_share_recipient(link, legacy_organization, out)))]
pub fn share_recipient<T>(
    link: Option<(bool, Option<T>)>,
    legacy_organization: T,
) -> ShareRecipient<T> {
    match link {
        Some((true, organization)) => ShareRecipient::Link { organization },
        Some((false, _)) => ShareRecipient::Unaccepted,
        None => ShareRecipient::Organization(legacy_organization),
    }
}

/// Select the organization or accepted link from the actual share.
#[allow(clippy::manual_map)] // The explicit match ties consent and audience to the same link.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures share_recipient_fields(share, subject, out)))]
pub fn recipient_for_share<'a>(
    share: &'a ResourceShare,
    subject: &SubjectId,
) -> ShareRecipient<&'a SubjectId> {
    let link = match &share.link {
        Some(link) => Some((
            accepted_home_subject(Some(&link.accepted_subjects), subject),
            match &link.audience {
                AgentShareAudience::Organization { organization_id } => Some(organization_id),
                _ => None,
            },
        )),
        None => None,
    };
    share_recipient(link, &share.target_org_id)
}

/// Collect the organizations whose standing could authorize this stream.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures observation_recipients_result(shares@, owner, caller, out@)))]
pub fn stream_recipients<'a>(
    shares: &'a [ResourceShare],
    owner: &'a ResourceOwner,
    caller: &SubjectId,
) -> Vec<&'a SubjectId> {
    let mut organizations = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= shares@.len(),
            organizations@ == share_recipient_organizations(shares@.take(index as int), caller),
        decreases shares.len() - index
    ))]
    while index < shares.len() {
        let recipient = recipient_for_share(&shares[index], caller);
        proof! {
            assert(shares@.take(index as int + 1).drop_last() =~= shares@.take(index as int));
            assert(shares@.take(index as int + 1).last() == shares@[index as int]);
            reveal_with_fuel(share_recipient_organizations, 2);
        }
        match recipient {
            ShareRecipient::Organization(organization)
            | ShareRecipient::Link { organization: Some(organization) } => {
                organizations.push(organization);
            }
            _ => (),
        }
        index += 1;
    }
    proof! {
        assert(shares@.take(index as int) =~= shares@);
    }
    if let ResourceOwner::Organization { subject } = owner {
        organizations.push(subject);
    }
    organizations
}

/// A policy share must still be valid, owned by the current owner and cover this scope.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures out == current_policy_share(share, scope)))]
pub fn eligible_policy_share(share: &ResourceShare, scope: &ResourceScope) -> bool {
    active_share(
        share.validate(),
        share_scope_matches(&share.owner, Some(&share.selector), scope),
        share.revoked_at.is_none(),
        true,
    )
}

/// Screen every share once and keep the exact authorized recipient and input row.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures policy_share_checks(shares@, scope, subject, out@)))]
pub fn check_policy_shares<'a>(
    shares: &'a [ResourceShare],
    scope: &ResourceScope,
    subject: &SubjectId,
) -> Vec<Option<CheckedPolicyShare<'a>>> {
    let mut checked = Vec::with_capacity(shares.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index == checked@.len() <= shares@.len(),
            forall |i: int| 0 <= i < index ==> policy_share_check(
                &shares@[i], scope, subject, #[trigger] checked@[i],
            ),
        decreases shares.len() - index
    ))]
    while index < shares.len() {
        let share = &shares[index];
        if eligible_policy_share(share, scope) {
            let recipient = recipient_for_share(share, subject);
            let membership_organization = match recipient {
                ShareRecipient::Organization(organization) => Some(organization),
                ShareRecipient::Link { organization } => organization,
                ShareRecipient::Unaccepted => None,
            };
            checked.push(Some(CheckedPolicyShare { share, recipient, membership_organization }));
        } else {
            checked.push(None);
        }
        index += 1;
    }
    checked
}

/// A compatible whole-Sandbox grant belongs to the same owner and organization.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures out == compatible_policy_share(share, scope, target_org)))]
pub fn compatible_policy_share_for(
    share: &ResourceShare,
    scope: &ResourceScope,
    target_org: &SubjectId,
) -> bool {
    let active = active_share(
        share.validate(),
        share_scope_matches(&share.owner, None, scope),
        share.revoked_at.is_none(),
        true,
    );
    supports_narrow_share(
        active,
        &share.selector,
        &scope.sandbox_id,
        share.mode,
        &share.target_org_id,
        target_org,
    )
}

/// Keep the exact organization grant and the share that supplied it.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures organization_share_contribution(share, scope, role, shares@, out)))]
fn organization_share_contributes<'a>(
    share: &'a ResourceShare,
    scope: &ResourceScope,
    role: OrganizationRole,
    shares: &[ResourceShare],
) -> ShareContribution<'a> {
    let whole = matches!(share.selector, ResourceSelector::Sandbox { .. });
    let role_share = matches!(share.mode, ShareMode::OrgRoles);
    let admin = matches!(role, OrganizationRole::Admin);
    let isolated = matches!(scope.sharing_isolation, SharingIsolation::IndependentlyIsolated);
    let mut compatible = false;
    if role_share && admin && !whole && !isolated {
        let mut index = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant
                index <= shares@.len(),
            invariant_except_break
                forall |i: int| 0 <= i < index ==> !compatible_policy_share(
                    &(#[trigger] shares@[i]), scope, &share.target_org_id,
                ),
                !compatible,
            ensures
                compatible <==> exists |i: int| 0 <= i < shares@.len()
                    && compatible_policy_share(&(#[trigger] shares@[i]), scope, &share.target_org_id),
            decreases shares.len() - index
        ))]
        while index < shares.len() {
            if compatible_policy_share_for(&shares[index], scope, &share.target_org_id) {
                compatible = true;
                break;
            }
            index += 1;
        }
    }
    let access = organization_share(role_share, admin, whole, isolated, compatible);
    ShareContribution {
        share,
        grant: organization_share_capabilities(&share.selector, access),
    }
}

/// An accepted link contributes only its own view or interaction profile.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures link_share_contribution(share, out)))]
fn link_share_contributes(share: &ResourceShare) -> ShareContribution<'_> {
    ShareContribution { share, grant: link_grant(share.mode) }
}

/// The organization and role observed for the retained membership.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ShareMembership<'a, T> {
    pub organization: &'a SubjectId,
    pub role: OrganizationRole,
    pub evidence: T,
}

/// Choose the capability profile and its audit evidence from the same checked share.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures checked_share_contribution(checked, scope, shares@, membership, out)))]
pub fn contribute_checked_share<'a, T>(
    checked: CheckedPolicyShare<'a>,
    scope: &ResourceScope,
    shares: &[ResourceShare],
    membership: Option<ShareMembership<'_, T>>,
) -> Option<(ShareContribution<'a>, Option<T>)> {
    let (organization, accepted_link) = match checked.recipient {
        ShareRecipient::Unaccepted => return None,
        ShareRecipient::Link { organization: None } => {
            return Some((link_share_contributes(checked.share), None));
        }
        ShareRecipient::Link { organization: Some(organization) } => (organization, true),
        ShareRecipient::Organization(organization) => (organization, false),
    };
    let membership = membership?;
    if !same_subject(membership.organization, organization) {
        return None;
    }
    let contribution = if accepted_link {
        link_share_contributes(checked.share)
    } else {
        organization_share_contributes(checked.share, scope, membership.role, shares)
    };
    Some((contribution, Some(membership.evidence)))
}

// Rule — A global read grant covers all viewing. Global control adds Agent
// interaction and Sandbox management while excluding bridge and sharing.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures operator_capabilities(read_all, control_any, out)))]
pub fn operator_grant(read_all: bool, control_any: bool) -> CapabilityGrant {
    if control_any {
        shared_grant(true, OrganizationShareGrant::SandboxManagement)
    } else if read_all {
        view_grant(true)
    } else {
        NO_GRANT
    }
}

// Rule — Organization owners grant all capabilities to an administrator and
// full viewing to other current members.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures organization_owner_capabilities(role, out)))]
pub fn organization_owner_grant(role: OrganizationRole) -> CapabilityGrant {
    if matches!(role, OrganizationRole::Admin) {
        owner_grant()
    } else {
        view_grant(true)
    }
}

// Rule — An accepted Agent link covers its files, with interaction only when
// the share is ViewWrite.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures link_capabilities(mode, out)))]
pub fn link_grant(mode: ShareMode) -> CapabilityGrant {
    let access = if matches!(mode, ShareMode::ViewWrite) {
        OrganizationShareGrant::AgentInteraction
    } else {
        OrganizationShareGrant::ViewOnly
    };
    shared_grant(true, access)
}

// Rule — An accepted share link without organization evidence must revalidate
// after thirty seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures direct_link_lifetime(out)))]
pub fn direct_link_seconds() -> u64 {
    30
}

// Rule — File viewing belongs to the whole-Sandbox grant only.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures organization_share_profile(selector, access, out)))]
pub fn organization_share_capabilities(
    selector: &ResourceSelector,
    access: OrganizationShareGrant,
) -> CapabilityGrant {
    shared_grant(matches!(selector, ResourceSelector::Sandbox { .. }), access)
}

// Rule — The share grants only its viewing and interaction profile. A narrow
// authorization cannot gain Sandbox management or the owner's bridge/sharing rights.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures shared_capabilities(files, access, out)))]
pub fn shared_grant(files: bool, access: OrganizationShareGrant) -> CapabilityGrant {
    let mut granted = view_grant(files);
    if matches!(
        access,
        OrganizationShareGrant::AgentInteraction | OrganizationShareGrant::SandboxManagement
    ) {
        let interaction = interaction_grant();
        granted.interact = interaction.interact;
        granted.resolve_approval = interaction.resolve_approval;
        granted.operate_agent = interaction.operate_agent;
    }
    granted.manage_sandbox = matches!(access, OrganizationShareGrant::SandboxManagement);
    granted
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures organization_share_grant(role_share, admin, whole_sandbox, isolated, compatible_sandbox, out)))]
pub fn organization_share(
    role_share: bool,
    admin: bool,
    whole_sandbox: bool,
    isolated: bool,
    compatible_sandbox: bool,
) -> OrganizationShareGrant {
    if role_share && admin {
        if whole_sandbox {
            return OrganizationShareGrant::SandboxManagement;
        }
        if isolated || compatible_sandbox {
            return OrganizationShareGrant::AgentInteraction;
        }
    }
    OrganizationShareGrant::ViewOnly
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures revalidation_refusal(usable, stale_candidate, out)))]
pub fn needs_revalidation(usable: bool, stale_candidate: bool) -> bool {
    stale_candidate && !usable
}

// Rule — Keep valid membership evidence. Remember every stale observation
// until the final decision knows whether any other grant remains usable.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures accumulated_membership_result(observed, stale, out)))]
pub fn accumulate_membership<T, E>(
    observed: Result<Option<T>, E>,
    stale: bool,
) -> (Option<T>, bool) {
    match observed {
        Ok(evidence) => (evidence, stale),
        Err(_) => (None, true),
    }
}

// Rule — Read evidence needs no operation window. Mutation evidence must
// have been observed no earlier than a check that has already started.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures operation_membership_result(start, observed, now, out)))]
pub fn membership_in_operation(start: Option<i128>, observed: i128, now: i128) -> bool {
    match start {
        None => true,
        Some(start) => start <= now && start <= observed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures fresh_membership(single, current, observed_in_operation, out)))]
pub fn membership_usable(single: bool, current: bool, observed_in_operation: bool) -> bool {
    single && current && observed_in_operation
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MatchedMembership<T> {
    pub evidence: T,
    pub single: bool,
    pub current: bool,
    pub observed_in_operation: bool,
}

// Rule — Preserve absence, refuse stale or ambiguous evidence, and return
// the exact current observation when all evidence requirements hold.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures selected_membership_result(candidate, stale, out)))]
pub fn resolve_membership<T, E>(
    candidate: Option<MatchedMembership<T>>,
    stale: E,
) -> Result<Option<T>, E> {
    let Some(candidate) = candidate else {
        return Ok(None);
    };
    if membership_usable(
        candidate.single,
        candidate.current,
        candidate.observed_in_operation,
    ) {
        Ok(Some(candidate.evidence))
    } else {
        Err(stale)
    }
}

/// Membership is evidence for one organization and one exact credential.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures out == evidence_matches(evidence, organization, credential)))]
pub fn matches_membership_identity(
    evidence: (&SubjectId, &CredentialContext),
    organization: &SubjectId,
    credential: &CredentialContext,
) -> bool {
    same_subject(evidence.0, organization) && same_membership_credential(evidence.1, credential)
}

// Rule — Identify the first matching membership and determine whether it is unique.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures membership_match_result(evidence@, organization, credential, out)))]
pub fn membership_match(
    evidence: &[(&SubjectId, &CredentialContext)],
    organization: &SubjectId,
    credential: &CredentialContext,
) -> Option<(usize, bool)> {
    let mut first = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= evidence@.len(),
            first_membership(evidence@, organization, credential, index as int, first),
            match_count_unique(evidence@, organization, credential, index as int, first),
        decreases evidence.len() - index
    ))]
    while index < evidence.len() {
        if matches_membership_identity(evidence[index], organization, credential) {
            if let Some(earlier) = first {
                proof! {
                    assert(evidence_matches(evidence@[index as int], organization, credential));
                    assert(first_membership(
                        evidence@, organization, credential, evidence@.len() as int, Some(earlier),
                    ));
                    assert(!match_count_unique(
                        evidence@, organization, credential, evidence@.len() as int, Some(earlier),
                    ));
                }
                return Some((earlier, false));
            }
            first = Some(index);
        }
        index += 1;
    }
    Some((first?, true))
}

// Rule — Only a request-bound read constrains principal validation to an
// expiry carried by its credential source.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures request_bound_expiration_result(source, out)))]
pub fn request_bound_expiration<T: Copy>(source: &CredentialSource<T>) -> Option<T> {
    match source {
        CredentialSource::RequestBoundRead { expires_at } => Some(*expires_at),
        _ => None,
    }
}

// Rule — Select the original expiry from independently expiring or
// request-bound credentials.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures credential_expiry_fields(source, out)))]
pub fn credential_expiration<T: Copy>(source: &CredentialSource<T>) -> Option<T> {
    match source {
        CredentialSource::Independent { expires_at } => *expires_at,
        CredentialSource::RequestBoundRead { expires_at } => Some(*expires_at),
        _ => None,
    }
}

// Rule — Preserve the projected deadline, using the observation instant if
// the credential has expired or the monotonic clock cannot represent it.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures credential_deadline_result(observed, projected, out)))]
pub fn projected_credential_deadline<T>(observed: T, projected: Option<T>) -> T {
    projected.unwrap_or(observed)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MembershipFreshness<'a> {
    pub monotonic_remaining: i128,
    pub retained: &'a CredentialContext,
    pub requested: &'a CredentialContext,
    pub organization: &'a SubjectId,
    pub observed: i128,
    pub expires: i128,
    pub now: i128,
}

/// Membership evidence belongs to one exact issuer, subject and credential.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures membership_credential_result(retained, requested, out)))]
pub fn same_membership_credential(retained: &CredentialContext, requested: &CredentialContext) -> bool {
    retained.issuer.as_str() == requested.issuer.as_str()
        && same_subject(&retained.subject, &requested.subject)
        && retained.credential_id.as_str() == requested.credential_id.as_str()
}

// Rule — A matching, valid organization observation is current within its wall and monotonic bounds and maximum age.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures current_membership(facts, out)))]
pub fn membership_current(facts: MembershipFreshness<'_>) -> bool {
    facts.monotonic_remaining > 0
        && same_membership_credential(facts.retained, facts.requested)
        && facts.retained.validate().is_ok()
        && facts.organization.as_str().chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(out: bool => ensures out == !c.is_whitespace()))]
            |c: char| !c.is_whitespace(),
        )
        && facts.observed <= facts.now
        && facts.now < facts.expires
        && facts.expires.abs_diff(facts.observed) <= u128::from(membership_age_seconds()) * 1_000_000_000
}

// Rule — Select the earlier clock deadline and keep a new deadline when none is retained.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures earliest_deadline_rule(retained, supplied, out)))]
pub fn earliest_deadline<T>(retained: Option<(i128, T)>, supplied: (i128, T)) -> T {
    match retained {
        Some((offset, clock)) if offset < supplied.0 => clock,
        _ => supplied.1,
    }
}

/// A provider observation can supply at most one minute of membership authority.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures membership_age_seconds_result(out)))]
pub fn membership_age_seconds() -> u64 {
    60
}

// Rule — An identified organization needs positive remaining observation and credential lifetimes.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures membership_expiry_rule(organization, observed_at, observation_limit, credential_limit, out)))]
pub fn membership_expiry<T>(
    organization: &SubjectId,
    observed_at: i128,
    observation_limit: Option<(i128, T)>,
    credential_limit: (i128, T),
) -> Option<T> {
    let limit = observation_limit?;
    if !organization.as_str().chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(out: bool => ensures out == !c.is_whitespace()))]
        |c: char| !c.is_whitespace(),
    ) || limit.0 <= observed_at
        || limit.0.abs_diff(observed_at) != u128::from(membership_age_seconds()) * 1_000_000_000
        || observed_at >= credential_limit.0
    {
        return None;
    }
    Some(earliest_deadline(Some(credential_limit), limit))
}

// Rule — Distinct protected capabilities cannot authorize one another.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures release_capability_match(requested, live, out)))]
pub fn same_release_capability(requested: ProtectedCapability, live: ProtectedCapability) -> bool {
    use ProtectedCapability::*;
    matches!(
        (requested, live),
        (ReadDetails, ReadDetails)
            | (ReadHistory, ReadHistory)
            | (ReadArtifacts, ReadArtifacts)
            | (ReadFiles, ReadFiles)
            | (Prompt, Prompt)
            | (ResolveApproval, ResolveApproval)
            | (OperateAgent, OperateAgent)
    )
}

// Rule — A derived independent authority must retain its origin, including
// the exact organization role or binding generation where present.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures release_independent_match(requested, live, out)))]
pub fn same_release_authority(
    requested: &IndependentAuthorityV1,
    live: &IndependentAuthorityV1,
) -> bool {
    use IndependentAuthorityV1::*;
    match (requested, live) {
        (GlobalOperator, GlobalOperator) => true,
        (
            OwningOrganization {
                issuer,
                organization,
                role,
            },
            OwningOrganization {
                issuer: live_issuer,
                organization: live_organization,
                role: live_role,
            },
        ) => {
            issuer.as_str() == live_issuer.as_str()
                && organization.as_str() == live_organization.as_str()
                && role.as_str() == live_role.as_str()
        }
        (
            ExternalBinding {
                binding,
                generation,
            },
            ExternalBinding {
                binding: live_binding,
                generation: live_generation,
            },
        ) => binding.as_str() == live_binding.as_str() && generation.get() == live_generation.get(),
        _ => false,
    }
}

// Rule — Only the exact live execution basis can issue a release.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures release_basis_match(requested, live, out)))]
pub fn matching_release_basis(
    requested: &ExecutionBasisV1,
    live: &ExecutionBasisV1,
) -> Result<(), ExecutionError> {
    use ExecutionBasisV1::*;
    let matches = match (requested, live) {
        (Share { grant }, Share { grant: live_grant }) => {
            grant.family.origin.as_str() == live_grant.family.origin.as_str()
                && grant.family.share_id.as_str() == live_grant.family.share_id.as_str()
                && grant.family.generation.get() == live_grant.family.generation.get()
                && grant.share_revision.get() == live_grant.share_revision.get()
                && grant.target_ancestry.as_str() == live_grant.target_ancestry.as_str()
                && same_release_capability(grant.capability, live_grant.capability)
                && grant.policy_revision.get() == live_grant.policy_revision.get()
                && grant.actor.as_str() == live_grant.actor.as_str()
        }
        (
            Independent {
                authority,
                owner,
                actor,
                target_ancestry,
                capability,
            },
            Independent {
                authority: live_authority,
                owner: live_owner,
                actor: live_actor,
                target_ancestry: live_target,
                capability: live_capability,
            },
        ) => {
            same_release_authority(authority, live_authority)
                && owner.as_str() == live_owner.as_str()
                && actor.as_str() == live_actor.as_str()
                && target_ancestry.as_str() == live_target.as_str()
                && same_release_capability(*capability, *live_capability)
        }
        (
            IndependentOwner {
                owner,
                actor,
                target_ancestry,
                capability,
            },
            IndependentOwner {
                owner: live_owner,
                actor: live_actor,
                target_ancestry: live_target,
                capability: live_capability,
            },
        ) => {
            owner.as_str() == live_owner.as_str()
                && actor.as_str() == live_actor.as_str()
                && target_ancestry.as_str() == live_target.as_str()
                && same_release_capability(*capability, *live_capability)
        }
        _ => false,
    };
    if matches {
        Ok(())
    } else {
        Err(ExecutionError::AuthorityChanged)
    }
}

// Rule — Preserve a first refusal before doing a final check, then return
// the original successful value only if the final check succeeds.
#[cfg_attr(verus_keep_ghost, verus_spec(out =>
    requires retained_recheck_answer(retained, recheck),
    ensures retained_after_recheck(retained, recheck, out),
))]
pub fn recheck_retained<T, E>(
    retained: Result<T, E>,
    recheck: impl FnOnce() -> Result<(), E>,
) -> Result<T, E> {
    let value = retained?;
    match recheck() {
        Ok(()) => Ok(value),
        Err(error) => Err(error),
    }
}

// Rule — An audit records the authorized target, attribution and every
// supplied observation with the exact scope and capture time.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures authorization_audit_record(scope, target, actor, capability, captured_at, observations, out)))]
pub fn build_audit(
    scope: AuditResource<'_>,
    target: ResourceTarget,
    actor: ResourceActor,
    capability: ResourceCapability,
    captured_at: String,
    observations: Vec<ResourceAuthorityObservation>,
) -> ResourceAuthorizationAudit {
    ResourceAuthorizationAudit {
        target,
        sandbox_id: scope.sandbox_id,
        sandbox_created_at: scope.sandbox_created_at.to_string(),
        owner: scope.owner,
        actor,
        policy_revision: scope.policy_revision,
        capability,
        captured_at,
        observations,
    }
}

// Rule — Make the supplied read available only after authorization succeeds.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures authorized_scope_result(authorization, read, out)))]
pub fn authorized_scope<T, E>(authorization: Result<(), E>, read: T) -> Result<T, E> {
    authorization?;
    Ok(read)
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures ordered_opening_result(deferred, local, snapshot, out)))]
pub fn opening_result<T, E>(
    deferred: Result<(), E>,
    local: Result<(), E>,
    snapshot: Result<T, E>,
) -> Result<T, E> {
    match deferred {
        Err(error) => Err(error),
        Ok(()) => match local {
            Err(error) => Err(error),
            Ok(()) => snapshot,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OpeningAuthorization {
    Binding { require_local: bool },
    Snapshot { require_local: bool },
}

// Rule — Binding custody resolves through the binding port. A local standing read is needed exactly when the deferred check does not cover this source and subject.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures opening_authorization_rule(source, covered, out)))]
pub fn opening_authorization<T>(
    source: &CredentialSource<T>,
    covered: bool,
) -> OpeningAuthorization {
    let require_local = !covered;
    if matches!(source, CredentialSource::Binding) {
        OpeningAuthorization::Binding { require_local }
    } else {
        OpeningAuthorization::Snapshot { require_local }
    }
}

/// The additive attribution is supported only when its field count and every one of its fields are.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures erasure_key_fields_result(fields@, out)))]
pub fn erasure_key_fields_supported(fields: &[(&str, Option<&str>)]) -> bool {
    if !erasure_key_count_supported(fields.len()) {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= fields.len(),
            forall |i: int| 0 <= i < index
                ==> erasure_key_field_result((#[trigger] fields@[i]).0, fields@[i].1, true),
        decreases fields.len() - index
    ))]
    while index < fields.len() {
        let (name, value) = fields[index];
        if !erasure_key_field_supported(name, value) {
            return false;
        }
        index += 1;
    }
    true
}

/// Operators and request fields that select a rolled back image update, and the receipt fields kept for it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RollbackReceiptPlan {
    pub conditions: [(&'static str, &'static str); 4],
    pub retained: [&'static str; 4],
}

// Rule — Keep the four receipt fields only for a failed request without any end time. Each operator compares its field with null.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures rollback_receipt_plan_result(out)))]
pub fn rollback_receipt_plan() -> RollbackReceiptPlan {
    RollbackReceiptPlan {
        conditions: [
            ("$ne", "$record.lifecycle.runtime_update.request.failure"),
            ("$eq", "$record.lifecycle.runtime_update.request.failed_at"),
            ("$eq", "$record.lifecycle.runtime_update.request.completed_at"),
            ("$eq", "$record.lifecycle.runtime_update.request.cancelled_at"),
        ],
        retained: [
            "op_terminal_result",
            "op_image_update_result",
            "op_image_update_target",
            "op_committed_phase",
        ],
    }
}

/// Operators and operands that compare a stored selector holding one identifier or a list of them.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoredSelectorPlan<'a> {
    pub list_test: (&'static str, &'a str),
    pub in_list: (&'static str, [&'a str; 2]),
    pub single: (&'static str, [&'a str; 2]),
}

// Rule — A stored list selects by membership and any other value by equality, so a malformed list still reaches the record reader.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures stored_selector_plan_result(field, expected, out)))]
pub fn stored_selector_plan<'a>(field: &'a str, expected: &'a str) -> StoredSelectorPlan<'a> {
    StoredSelectorPlan {
        list_test: ("$isArray", field),
        in_list: ("$in", [expected, field]),
        single: ("$eq", [field, expected]),
    }
}

/// A scanned member may be removed only with the scope of its family and a barrier operation that was scanned with it.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures erasure_member_removable_result(stored, family, barrier, operations@, out)))]
pub fn erasure_member_removable(
    stored: &RetainedErasureKeys<'_>,
    family: &RetainedErasureKeys<'_>,
    barrier: Option<&str>,
    operations: &[String],
) -> bool {
    same_erasure_scope(stored, family) && erasure_operation_observed(barrier, operations)
}

/// A scanned operation may be removed only with the origin of its family and the same scope. The scope is read only after the origin.
#[cfg_attr(verus_keep_ghost, verus_spec(out =>
    requires erasure_operation_scope_asked(operation, control) ==> scope.requires(()) && single_scope_answer(scope),
    ensures erasure_operation_removable_result(operation, control, scope, out)
))]
pub fn erasure_operation_removable<E, S: FnOnce() -> Result<bool, E>>(
    operation: &RevocationKeyV1,
    control: &GrantFamilyKey,
    scope: S,
) -> Result<bool, E> {
    if erasure_operation_has_origin(operation, control) {
        scope()
    } else {
        Ok(false)
    }
}

/// A membership is compared with the clocks only when it is the single match for its organization and credential.
#[cfg_attr(verus_keep_ghost, verus_spec(out =>
    requires single ==> current.requires(()) && single_current_answer(current),
    ensures single_membership_current_result(single, current, out)
))]
pub fn single_membership_current<F: FnOnce() -> bool>(single: bool, current: F) -> bool {
    single && current()
}

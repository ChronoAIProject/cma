//! Bind an existing resource decision to this transaction's exact ancestry.
use super::{
    parent_fence::recovery_parent_fence_write,
    policy_fence::{recovery_policy_fence_matches, recovery_share_count_fits, PolicyFence},
};
use crate::{
    agent_access_requests::worker_rules::exactly_one_match,
    agent_log_segments::{
        log_store::AgentLogs, transaction_scope::TransactionScope, TransactionLogError,
    },
    workspaces::read_workspace,
    worktrees::read_worktree,
    CoreStore, DOCUMENT_SCHEMA_VERSION,
};
use cma_kit_mongo::signed;
use layer2_core::{
    resource_access::{
        AccessDecision, AuthorizedResource, ResourceAccessSnapshot, ResourceAccessStoreError,
        ResourceCapability, ResourceLineage, ResourcePolicyFence, ResourcePolicyRecord,
        ResourceScope, ResourceShare, ResourceTarget, MAX_ACTIVE_RESOURCE_SHARES,
    },
    sandbox::{
        agent_capacity_recovery::{state::RecoveryRequest, CapacityRecoveryContext},
        store::SandboxStoreError,
        Agent, Sandbox,
    },
    AgentId, SandboxId,
};
use mongodb::{
    bson::{doc, Document},
    Collection,
};

#[doc(hidden)]
pub mod rules;
use rules::{access_unchanged, policy_unchanged, whole_lineage, Access};

/// The application's collections and row readers for one Agent, its parents and their access records.
pub struct RecoveryLineageStore<'a> {
    pub agents: &'a Collection<Document>,
    pub sandboxes: &'a Collection<Document>,
    pub workspaces: &'a Collection<Document>,
    pub worktrees: &'a Collection<Document>,
    pub policies: &'a Collection<Document>,
    pub shares: &'a Collection<Document>,
    pub read_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
    pub read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    pub read_policy: fn(&Document) -> Result<ResourcePolicyRecord, ResourceAccessStoreError>,
    pub read_share: fn(&SandboxId, &Document) -> Result<ResourceShare, ResourceAccessStoreError>,
}

/// The application's segmented log and Core Store beside the records of the ancestry.
pub struct RecoveryStore<'a, A, P> {
    pub log: AgentLogs<'a, A, P>,
    pub core: &'a CoreStore,
    pub lineage: RecoveryLineageStore<'a>,
}

pub struct Authority {
    resource: ResourceAccessSnapshot,
}

impl Authority {
    // formal: core — Give the lineage to a recovery only when the Agent and both of its parents were captured. | Layer 2 context | Borrow the captured records and refuse with the conflict. | agent_capacity_recovery::authority::rules::whole_lineage
    pub fn context(&self) -> Result<CapacityRecoveryContext<'_>, TransactionLogError> {
        let lineage = &self.resource.lineage;
        let (agent, workspace, worktree) = whole_lineage(
            lineage.agent.as_ref(),
            lineage.workspace.as_ref(),
            lineage.worktree.as_ref(),
        )
        .ok_or(SandboxStoreError::Conflict)?;
        Ok(CapacityRecoveryContext {
            agent,
            sandbox: &lineage.sandbox,
            workspace,
            worktree,
        })
    }
}

/// A decision that was made before this transaction and is asked again in it.
pub trait RecoveryAuthority: Send + Sync {
    fn snapshot(&self) -> &ResourceAccessSnapshot;
    fn require(&self) -> Result<(), TransactionLogError>;
    fn require_request(&self, request: &RecoveryRequest) -> Result<(), TransactionLogError>;
}

impl RecoveryAuthority for AuthorizedResource {
    // formal: no decision — Borrow the snapshot of the decision.
    fn snapshot(&self) -> &ResourceAccessSnapshot {
        &self.snapshot
    }
    // formal: no decision — Ask the decision of this caller.
    fn require(&self) -> Result<(), TransactionLogError> {
        operates(&self.decision)
    }
    // formal: no decision — An authorized caller is bound by its decision and not by a request.
    fn require_request(&self, _: &RecoveryRequest) -> Result<(), TransactionLogError> {
        self.require()
    }
}

#[doc(hidden)]
// formal: blocked — Let only a decision that may operate the Agent pass. | cma-access AccessDecision | The decision proves its own answer. This function only names the needed capability, and every refusal has the same text. | recovery_authority::only_an_operator_keeps_the_authority
pub fn operates(decision: &AccessDecision) -> Result<(), TransactionLogError> {
    decision
        .require(ResourceCapability::OperateAgent)
        .map_err(|_| {
            SandboxStoreError::InvalidTransaction(
                "current capacity recovery authorization is required",
            )
            .into()
        })
}

// formal: no decision — Ask the original decision first and then capture its lineage again.
pub async fn capture(
    store: &RecoveryLineageStore<'_>,
    authorized: &dyn RecoveryAuthority,
    id: &AgentId,
    scope: &mut TransactionScope<'_>,
) -> Result<Authority, TransactionLogError> {
    require(authorized)?;
    capture_snapshot(store, authorized.snapshot(), id, scope).await
}

// Used to verify a candidate accepted-work proof before issuing its opaque
// authority. This helper alone grants no mutation or runtime permission.
// formal: core — Accept only the unchanged Agent, parents, policy and shares of the snapshot. | MongoDB driver, BSON and Layer 2 access scope | Read the four records, the policy and every known share in the original order on the caller's transaction. Also decided by agent_capacity_recovery::authority::rules::policy_unchanged, agent_capacity_recovery::policy_fence::recovery_share_count_fits, agent_capacity_recovery::policy_fence::recovery_policy_fence_matches. | agent_capacity_recovery::authority::rules::access_unchanged
pub(super) async fn capture_snapshot(
    store: &RecoveryLineageStore<'_>,
    snapshot: &ResourceAccessSnapshot,
    id: &AgentId,
    scope: &mut TransactionScope<'_>,
) -> Result<Authority, TransactionLogError> {
    let target = ResourceTarget::Agent {
        agent_id: id.clone(),
    };
    let agent = (store.read_agent)(
        &scope
            .find_one(store.agents, doc! {"_id": id.as_str()})
            .await
            .map_err(TransactionLogError::Driver)?
            .ok_or(SandboxStoreError::NotFound)?,
    )?;
    let sandbox = (store.read_sandbox)(
        &scope
            .find_one(store.sandboxes, doc! {"_id": agent.sandbox_id.as_str()})
            .await
            .map_err(TransactionLogError::Driver)?
            .ok_or(SandboxStoreError::Conflict)?,
    )?;
    let workspace = read_workspace(
        &scope
            .find_one(store.workspaces, doc! {"_id": agent.workspace_id.as_str()})
            .await
            .map_err(TransactionLogError::Driver)?
            .ok_or(SandboxStoreError::Conflict)?,
    )?;
    let worktree = read_worktree(
        &scope
            .find_one(store.worktrees, doc! {"_id": agent.worktree_id.as_str()})
            .await
            .map_err(TransactionLogError::Driver)?
            .ok_or(SandboxStoreError::Conflict)?,
    )?;
    let policy = scope
        .find_one(store.policies, doc! {"_id": sandbox.id.as_str()})
        .await
        .map_err(TransactionLogError::Driver)?
        .as_ref()
        .map(store.read_policy)
        .transpose()
        .map_err(|_| SandboxStoreError::Conflict)?;
    if !policy_unchanged(
        policy.as_ref(),
        snapshot.policy.as_ref(),
        <ResourcePolicyRecord as PartialEq>::eq,
    ) {
        return Err(SandboxStoreError::Conflict.into());
    }
    // Every share mutation advances the policy revision and fences the Sandbox.
    // Read each previously authorized share as well; the bounded policy snapshot
    // and exact revision equality also reject additions outside this list.
    let mut shares = Vec::with_capacity(snapshot.shares.len());
    if !recovery_share_count_fits(snapshot.shares.len(), MAX_ACTIVE_RESOURCE_SHARES) {
        return Err(SandboxStoreError::Conflict.into());
    }
    for share in &snapshot.shares {
        let row = scope
            .find_one(store.shares, doc! {"_id": &share.id})
            .await
            .map_err(TransactionLogError::Driver)?
            .ok_or(SandboxStoreError::Conflict)?;
        shares
            .push((store.read_share)(&sandbox.id, &row).map_err(|_| SandboxStoreError::Conflict)?);
    }
    let current = ResourceAccessSnapshot {
        lineage: ResourceLineage {
            agent: Some(agent),
            sandbox,
            workspace: Some(workspace),
            worktree: Some(worktree),
        },
        policy,
        shares,
    };
    if !recovery_policy_fence_matches(
        policy_fence_values(&current.fence()),
        policy_fence_values(&snapshot.fence()),
    ) {
        return Err(SandboxStoreError::Conflict.into());
    }
    let scope = |snapshot: &ResourceAccessSnapshot| {
        snapshot
            .scope(&target)
            .map_err(|_| SandboxStoreError::Conflict)
    };
    let (observed, granted) = (scope(&current)?, scope(snapshot)?);
    if !access_unchanged(
        covered(&observed, &current),
        covered(&granted, snapshot),
        <ResourceScope as PartialEq>::eq,
        <ResourceLineage as PartialEq>::eq,
        <Vec<ResourceShare> as PartialEq>::eq,
    ) {
        return Err(SandboxStoreError::Conflict.into());
    }
    Ok(Authority { resource: current })
}

// formal: no decision — Borrow the scope, the lineage and the shares of one snapshot.
fn covered<'a>(
    scope: &'a ResourceScope,
    snapshot: &'a ResourceAccessSnapshot,
) -> Access<'a, ResourceScope, ResourceLineage, Vec<ResourceShare>> {
    Access {
        scope,
        lineage: &snapshot.lineage,
        shares: &snapshot.shares,
    }
}

// formal: no decision — Borrow the original Sandbox identity, creation time and policy revision.
fn policy_fence_values(fence: &ResourcePolicyFence) -> PolicyFence<'_> {
    PolicyFence {
        sandbox: fence.sandbox_id.as_str(),
        created_at: &fence.sandbox_created_at,
        revision: fence.policy_revision,
    }
}

// formal: no decision — Forward to the original decision.
pub fn require(authorized: &dyn RecoveryAuthority) -> Result<(), TransactionLogError> {
    authorized.require()
}

/// Resource-policy mutations also fence the Sandbox. These real parent writes
/// serialize stop/retirement, policy changes and home/runtime replacement with
/// the Agent CAS owned solely by writer_commit::persist.
// formal: core — Apply the exact revision-qualified parent write and require one matching row. | MongoDB driver | Write the three parents in their original order with the exact filter of parent_fence::recovery_parent_fence_write. | agent_access_requests::worker_rules::exactly_one_match
pub async fn fence_parents(
    store: &RecoveryLineageStore<'_>,
    authority: &Authority,
    scope: &mut TransactionScope<'_>,
) -> Result<(), TransactionLogError> {
    let context = authority.context()?;
    for (collection, id, revision) in [
        (
            store.sandboxes,
            context.sandbox.id.as_str(),
            context.sandbox.revision,
        ),
        (
            store.workspaces,
            context.workspace.id.as_str(),
            context.workspace.revision,
        ),
        (
            store.worktrees,
            context.worktree.id.as_str(),
            context.worktree.revision,
        ),
    ] {
        let revision = signed(revision, "capacity recovery parent revision")
            .map_err(SandboxStoreError::Corrupt)?;
        let (filter, update) = recovery_parent_fence_write(
            id,
            DOCUMENT_SCHEMA_VERSION,
            revision,
            context.agent.owner.as_str(),
        );
        let result = scope
            .update_one(collection, filter, update)
            .await
            .map_err(TransactionLogError::Driver)?;
        if !exactly_one_match(result.matched_count) {
            return Err(SandboxStoreError::Conflict.into());
        }
    }
    Ok(())
}

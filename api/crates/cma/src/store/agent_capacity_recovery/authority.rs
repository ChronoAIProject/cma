//! Bind an existing resource decision to this transaction's exact ancestry.
use cma_core_store::{
    agent_access_requests::worker_rules::exactly_one_match,
    agent_capacity_recovery::{
        parent_fence::recovery_parent_fence_write,
        policy_fence::{recovery_policy_fence_matches, recovery_share_count_fits, PolicyFence},
    },
};
use layer2_core::resource_access::{
    AuthorizedResource, ResourceAccessSnapshot, ResourceCapability, ResourceLineage,
    ResourcePolicyFence, ResourceTarget,
};
use layer2_core::sandbox::{
    agent_capacity_recovery::CapacityRecoveryContext, store::SandboxStoreError,
};
use layer2_core::AgentId;
use mongodb::bson::doc;

use crate::store::{
    agent_log_integrity::TransactionLogError,
    agent_log_segments::transaction_scope::TransactionScope,
    agents::read_agent,
    resource_access::{read_inventory_policy, records::read_share},
    sandbox_mongo::{signed, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION},
    sandboxes::read_sandbox,
    workspaces::read_workspace,
    worktrees::read_worktree,
};

pub(super) struct Authority {
    resource: ResourceAccessSnapshot,
}

impl Authority {
    pub(super) fn context(&self) -> Result<CapacityRecoveryContext<'_>, TransactionLogError> {
        let lineage = &self.resource.lineage;
        Ok(CapacityRecoveryContext {
            agent: lineage.agent.as_ref().ok_or(SandboxStoreError::Conflict)?,
            sandbox: &lineage.sandbox,
            workspace: lineage
                .workspace
                .as_ref()
                .ok_or(SandboxStoreError::Conflict)?,
            worktree: lineage
                .worktree
                .as_ref()
                .ok_or(SandboxStoreError::Conflict)?,
        })
    }
}

pub(in crate::store) trait RecoveryAuthority: Send + Sync {
    fn snapshot(&self) -> &ResourceAccessSnapshot;
    fn require(&self) -> Result<(), TransactionLogError>;
    fn require_request(
        &self,
        request: &layer2_core::sandbox::agent_capacity_recovery::state::RecoveryRequest,
    ) -> Result<(), TransactionLogError>;
}

impl RecoveryAuthority for AuthorizedResource {
    fn snapshot(&self) -> &ResourceAccessSnapshot {
        &self.snapshot
    }
    fn require(&self) -> Result<(), TransactionLogError> {
        self.decision
            .require(ResourceCapability::OperateAgent)
            .map_err(|_| {
                SandboxStoreError::InvalidTransaction(
                    "current capacity recovery authorization is required",
                )
                .into()
            })
    }
    fn require_request(
        &self,
        _: &layer2_core::sandbox::agent_capacity_recovery::state::RecoveryRequest,
    ) -> Result<(), TransactionLogError> {
        self.require()
    }
}

pub(super) async fn capture(
    store: &MongoSandboxStore,
    authorized: &dyn RecoveryAuthority,
    id: &AgentId,
    scope: &mut TransactionScope<'_>,
) -> Result<Authority, TransactionLogError> {
    require(authorized)?;
    capture_snapshot(store, authorized.snapshot(), id, scope).await
}

// Used to verify a candidate accepted-work proof before issuing its opaque
// authority. This helper alone grants no mutation or runtime permission.
pub(super) async fn capture_snapshot(
    store: &MongoSandboxStore,
    snapshot: &ResourceAccessSnapshot,
    id: &AgentId,
    scope: &mut TransactionScope<'_>,
) -> Result<Authority, TransactionLogError> {
    let target = ResourceTarget::Agent {
        agent_id: id.clone(),
    };
    let agent = read_agent(
        &scope
            .find_one(&store.agents, doc! {"_id": id.as_str()})
            .await
            .map_err(TransactionLogError::Driver)?
            .ok_or(SandboxStoreError::NotFound)?,
    )?;
    let sandbox = read_sandbox(
        &scope
            .find_one(&store.sandboxes, doc! {"_id": agent.sandbox_id.as_str()})
            .await
            .map_err(TransactionLogError::Driver)?
            .ok_or(SandboxStoreError::Conflict)?,
    )?;
    let workspace = read_workspace(
        &scope
            .find_one(&store.workspaces, doc! {"_id": agent.workspace_id.as_str()})
            .await
            .map_err(TransactionLogError::Driver)?
            .ok_or(SandboxStoreError::Conflict)?,
    )?;
    let worktree = read_worktree(
        &scope
            .find_one(&store.worktrees, doc! {"_id": agent.worktree_id.as_str()})
            .await
            .map_err(TransactionLogError::Driver)?
            .ok_or(SandboxStoreError::Conflict)?,
    )?;
    let policy = scope
        .find_one(&store.resource_policies, doc! {"_id": sandbox.id.as_str()})
        .await
        .map_err(TransactionLogError::Driver)?
        .as_ref()
        .map(read_inventory_policy)
        .transpose()
        .map_err(|_| SandboxStoreError::Conflict)?;
    if policy != snapshot.policy {
        return Err(SandboxStoreError::Conflict.into());
    }
    // Every share mutation advances the policy revision and fences the Sandbox.
    // Read each previously authorized share as well; the bounded policy snapshot
    // and exact revision equality also reject additions outside this list.
    let mut shares = Vec::with_capacity(snapshot.shares.len());
    if !recovery_share_count_fits(
        snapshot.shares.len(),
        layer2_core::resource_access::MAX_ACTIVE_RESOURCE_SHARES,
    ) {
        return Err(SandboxStoreError::Conflict.into());
    }
    for share in &snapshot.shares {
        let row = scope
            .find_one(&store.resource_shares, doc! {"_id": &share.id})
            .await
            .map_err(TransactionLogError::Driver)?
            .ok_or(SandboxStoreError::Conflict)?;
        shares.push(read_share(&sandbox.id, &row).map_err(|_| SandboxStoreError::Conflict)?);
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
    if current
        .scope(&target)
        .map_err(|_| SandboxStoreError::Conflict)?
        != snapshot
            .scope(&target)
            .map_err(|_| SandboxStoreError::Conflict)?
        || current.lineage != snapshot.lineage
        || current.shares != snapshot.shares
    {
        return Err(SandboxStoreError::Conflict.into());
    }
    Ok(Authority { resource: current })
}

// formal: no decision — Borrow the original Sandbox identity, creation time and policy revision.
fn policy_fence_values(fence: &ResourcePolicyFence) -> PolicyFence<'_> {
    PolicyFence {
        sandbox: fence.sandbox_id.as_str(),
        created_at: &fence.sandbox_created_at,
        revision: fence.policy_revision,
    }
}

pub(super) fn require(authorized: &dyn RecoveryAuthority) -> Result<(), TransactionLogError> {
    authorized.require()
}

/// Resource-policy mutations also fence the Sandbox. These real parent writes
/// serialize stop/retirement, policy changes and home/runtime replacement with
/// the Agent CAS owned solely by writer_commit::persist.
// formal: blocked — Apply the exact revision-qualified parent write and require one matching row. | MongoDB driver | Core Store proves recovery_parent_fence_plan. This function sends each planned write in the caller transaction and compares the matched count. | store::sandbox_mongo_integration_tests::agent_capacity_recovery_tests::composition::capacity_composition_accepts_and_settles_with_new_admission_disabled
pub(super) async fn fence_parents(
    store: &MongoSandboxStore,
    authority: &Authority,
    scope: &mut TransactionScope<'_>,
) -> Result<(), TransactionLogError> {
    let context = authority.context()?;
    for (collection, id, revision) in [
        (
            &store.sandboxes,
            context.sandbox.id.as_str(),
            context.sandbox.revision,
        ),
        (
            &store.workspaces,
            context.workspace.id.as_str(),
            context.workspace.revision,
        ),
        (
            &store.worktrees,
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

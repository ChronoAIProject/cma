use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::sandbox_transactions::ApplyError;
use crate::store::sandboxes::read_sandbox;
use cma_am_mongo_primitives::guarded::{check_fence, FenceCheck};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, Sandbox};
use mongodb::bson::{self, doc, Document};
use mongodb::ClientSession;

use super::{
    conflict, corrupt, db_unavailable, domain_error, guarded_error, RetainedReviveInputs,
    ReviveBatchDispatch, ReviveCredentialRenewal,
};

impl MongoSandboxStore {
    /// Build the batch from one fenced snapshot. A dispatched batch reuses
    /// the original deletion set even if a removal has since queued another.
    pub(crate) async fn read_retained_revive_inputs(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<RetainedReviveInputs>, SandboxStoreError> {
        use crate::sandbox::worker::fenced_timeout::OperationResource;
        use crate::store::sandbox_mongo::start_transaction;
        use crate::store::transaction_terminal::GuardedTerminal as _;
        use crate::store::work_schema::sandbox_phase_filter;
        use crate::store::worktrees::read_worktree;
        use layer2_core::sandbox::WorktreeStatus;

        if ctx.resource != OperationResource::Sandbox
            || ctx.lease.op_kind != MajorOpKind::ReviveSandbox
            || ctx.lease.phase != OpExecPhase::Executing
        {
            return Ok(None);
        }
        let mut session = self.client.start_session().await.map_err(db_unavailable)?;
        start_transaction(&mut session)
            .await
            .map_err(db_unavailable)?;
        let captured = async {
            if check_fence(
                &self.sandboxes,
                &mut session,
                ctx.resource_id(),
                ctx.lease.op_fence,
            )
            .await
            .map_err(guarded_error)?
                != FenceCheck::Current
            {
                return Ok(None);
            }
            let mut predicate = sandbox_phase_filter(
                SandboxStatus::Reviving.as_str(),
                ctx,
                OpExecPhase::Executing,
                true,
            )
            .map_err(ApplyError::Domain)?;
            predicate.insert(
                "$and",
                [doc! {
                    "$expr": { "$lt": [{ "$toLong": "$$NOW" }, "$op_lease.deadline_at_ms"] }
                }],
            );
            let Some(row) = self
                .sandboxes
                .find_one(predicate)
                .session(&mut session)
                .await
                .map_err(ApplyError::Driver)?
            else {
                return Ok(None);
            };
            let sandbox = read_sandbox(&row).map_err(ApplyError::Domain)?;
            let retained = sandbox
                .lifecycle
                .suspended_runtime
                .as_ref()
                .ok_or_else(conflict)?;
            if sandbox.lifecycle.runtime_generation_high_water != ctx.runtime_generation
                || row.get_str("runtime_image").ok() != Some(retained.runtime_version.as_str())
            {
                return Err(corrupt(
                    "Op 7 pins disagree with the retained runtime".into(),
                ));
            }
            let lease =
                bson::deserialize_from_bson(row.get("op_lease").ok_or_else(conflict)?.clone())
                    .map_err(|error| corrupt(error.to_string()))?;
            let credential_renewal = ReviveCredentialRenewal::admitted(&row, &sandbox)?;
            let tombstones = match row.get("op_revive_dispatch") {
                Some(value) => {
                    bson::deserialize_from_bson::<ReviveBatchDispatch>(value.clone())
                        .map_err(|error| corrupt(error.to_string()))?
                        .tombstones
                }
                None => {
                    self.read_retained_reopen_tombstones(&mut session, &sandbox, ctx.lease.op_fence)
                        .await?
                }
            };
            let agents = self
                .read_paused_revive_agents(&sandbox, &mut session)
                .await?;
            let mut slots = Vec::with_capacity(agents.len());
            for agent in agents {
                let row = self
                    .worktrees
                    .find_one(doc! {
                        "_id": agent.worktree_id.as_str(),
                        "sandbox_id": sandbox.id.as_str(),
                        "workspace_id": agent.workspace_id.as_str(),
                        "owner": sandbox.owner.as_str(),
                        "status": "ready",
                    })
                    .session(&mut session)
                    .await
                    .map_err(ApplyError::Driver)?
                    .ok_or_else(conflict)?;
                let worktree = read_worktree(&row).map_err(ApplyError::Domain)?;
                if worktree.status != WorktreeStatus::Ready
                    || worktree.agent_id.as_ref() != Some(&agent.id)
                {
                    return Err(conflict());
                }
                slots.push((agent, worktree));
            }
            Ok(Some(RetainedReviveInputs {
                lease,
                sandbox,
                slots,
                tombstones,
                credential_renewal,
            }))
        }
        .await;
        session.abort_guarded().await.map_err(db_unavailable)?;
        captured.map_err(domain_error)
    }

    pub(super) async fn read_paused_revive_agents(
        &self,
        sandbox: &Sandbox,
        session: &mut ClientSession,
    ) -> Result<Vec<Agent>, ApplyError> {
        use crate::store::agents::read_agent;
        use layer2_core::sandbox::{store::MAX_SANDBOX_LIFECYCLE_AGENTS, AgentStatus};

        let mut cursor = self
            .agents
            .find(doc! {
                "sandbox_id": sandbox.id.as_str(),
                "status": "paused",
            })
            .sort(doc! {"_id": 1})
            .limit(MAX_SANDBOX_LIFECYCLE_AGENTS as i64 + 1)
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        let mut agents = Vec::new();
        while let Some(row) = cursor.next(&mut *session).await {
            let row = row.map_err(ApplyError::Driver)?;
            if agents.len() == MAX_SANDBOX_LIFECYCLE_AGENTS {
                return Err(corrupt("too many Agents for retained Revive".into()));
            }
            let agent = read_agent(&row).map_err(ApplyError::Domain)?;
            if agent.sandbox_id != sandbox.id
                || agent.owner != sandbox.owner
                || agent.status != AgentStatus::Paused
            {
                return Err(conflict());
            }
            agents.push(agent);
        }
        Ok(agents)
    }
}

pub(super) fn read_revive_authority(
    row: &Document,
    generation: u64,
    payload_sha256: &str,
) -> Result<(Sandbox, ReviveBatchDispatch), ApplyError> {
    let dispatch: ReviveBatchDispatch = bson::deserialize_from_bson(
        row.get("op_revive_dispatch")
            .cloned()
            .ok_or_else(conflict)?,
    )
    .map_err(|error| corrupt(error.to_string()))?;
    let sandbox = read_sandbox(row).map_err(ApplyError::Domain)?;
    let source = sandbox
        .lifecycle
        .suspended_runtime
        .as_ref()
        .ok_or_else(conflict)?;
    if dispatch.payload_sha256 != payload_sha256
        || dispatch.runtime_id != source.runtime_id
        || source.boot_id.as_ref() == Some(&dispatch.boot_id)
        || sandbox.lifecycle.runtime_generation_high_water != generation
        || row.get_str("runtime_image").ok() != Some(source.runtime_version.as_str())
        || sandbox
            .retained_home_recovery()
            .is_none_or(|home| home.home_identity != dispatch.home_identity)
    {
        return Err(conflict());
    }
    Ok((sandbox, dispatch))
}

pub(super) fn retained_snapshot_matches(
    row: &Document,
    expected: &Sandbox,
) -> Result<bool, ApplyError> {
    let actual = read_sandbox(row).map_err(ApplyError::Domain)?;
    let mut expected = expected.clone();
    if let (Some(previous), Some(current)) = (
        expected.operation_lease().cloned(),
        actual.operation_lease(),
    ) {
        let mut renewed = previous.clone();
        renewed.lease_until_ms = current.lease_until_ms;
        if renewed == *current && previous.lease_until_ms <= current.lease_until_ms {
            expected.hydrate_operation_lease(Some(renewed));
        }
    }
    Ok(actual == expected)
}

pub(super) async fn read_revive_credential(
    scope: &mut crate::store::agent_log_segments::transaction_scope::TransactionScope<'_>,
    custody: &crate::store::MongoSandboxCredentialStore,
    current: &Sandbox,
    authority: &layer2_core::sandbox::SandboxCredentialAuthority,
    plan: &layer3_adapter::wire::v4::CredentialPlan,
) -> Result<layer2_core::sandbox::SandboxCredentialAuthority, ApplyError> {
    let material = custody
        .get_in_scope(&current.id, authority.generation, scope)
        .await
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Unavailable(error.to_string())))?
        .ok_or_else(conflict)?;
    if material.sandbox_id != current.id
        || material.owner != current.owner
        || material.source != current.credential.source
        || material.authority != *authority
        || !material.matches_source()
        || !material.matches_connection(current)
    {
        return Err(conflict());
    }
    let issued = material.authority.clone();
    if material.into_runtime_plan() != *plan {
        return Err(conflict());
    }
    Ok(issued)
}

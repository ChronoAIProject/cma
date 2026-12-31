use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::sandbox_transactions::ApplyError;
use crate::store::sandboxes::read_sandbox;
use cma_core_store::retained_provider_readback::{
    revive_readback_rules::{
        compared_lease, retained_custody, retained_read_guard, retained_target,
        stored_target_matches, RetainedCustody, RetainedReadGuard, RetainedTarget,
    },
    rules::{retained_provider_counters_match, StoredCounter},
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, RuntimeBinding, Sandbox};
use mongodb::bson::{self, doc, Document};
use mongodb::ClientSession;

use super::{
    conflict, corrupt, db_unavailable, domain_error, RetainedReviveInputs, ReviveBatchDispatch,
    ReviveCredentialRenewal,
};

impl MongoSandboxStore {
    /// Read the retained source while the current operation excludes any
    /// admitted Resume or reopen. A provider observation is still required.
    pub(crate) async fn read_revive_unlaunched_source(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<Sandbox>, SandboxStoreError> {
        Ok(self
            .read_revive_provider_source(
                ctx,
                doc! {
                    "op_runtime_transition_permit": {"$exists": false},
                    "op_revive_dispatch": {"$exists": false},
                    "op_revive_rollback_suspend_permit": {"$exists": false},
                },
            )
            .await?
            .map(|(sandbox, _)| sandbox))
    }

    // formal: core — Route the pinned allocation through the retained target rule before reading Revive evidence. | retained_provider_readback::revive_readback_rules::retained_target
    pub(super) async fn read_revive_provider_source(
        &self,
        ctx: &OperationContext,
        evidence: Document,
    ) -> Result<Option<(Sandbox, Document)>, SandboxStoreError> {
        let Some(RetainedTarget::Revive(allocation)) = retained_target(
            MajorOpKind::ReviveSandbox,
            &ctx.quiescence_target,
            ctx.runtime_generation,
        ) else {
            return Ok(None);
        };
        let Some((sandbox, row)) = self
            .read_retained_provider_row(
                ctx,
                MajorOpKind::ReviveSandbox,
                SandboxStatus::Reviving,
                evidence,
            )
            .await?
        else {
            return Ok(None);
        };
        let source = verified_revive_source(&sandbox, &row)?;
        let recovery = sandbox
            .retained_home_recovery()
            .ok_or(SandboxStoreError::Conflict)?;
        let home = sandbox
            .lifecycle
            .home
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        let native = home
            .receipt
            .as_ref()
            .and_then(|receipt| receipt.native_authority.as_ref())
            .ok_or(SandboxStoreError::Conflict)?;
        let retained_claim = home
            .retained_native_claim()
            .ok_or(SandboxStoreError::Conflict)?;
        if sandbox.runtime.is_some()
            || sandbox.lifecycle.runtime_generation_high_water != ctx.runtime_generation
            || Some(recovery.source_generation) != source.provision_generation
            || recovery.source_generation >= ctx.runtime_generation
            || allocation.allocation_id != sandbox.id.as_str()
            || allocation.claim.is_none_or(|claim| {
                claim.uid != retained_claim.uid
                    || claim.resource_version != retained_claim.resource_version
            })
            || allocation
                .controller_uid
                .is_some_and(|controller| controller != native.sandbox_uid)
        {
            return Err(SandboxStoreError::Conflict);
        }
        recovery
            .validate_for(&sandbox)
            .map_err(|_| SandboxStoreError::Conflict)?;
        sandbox
            .require_unpublished_runtime_quiescence()
            .map_err(|_| SandboxStoreError::Conflict)?;
        Ok(Some((sandbox, row)))
    }

    /// Majority read of the exact current retained operation, including scalar
    /// phase guards, the original deadline and any forward-only lease renewal.
    // formal: core — Compare the decoded target and renewable lease before returning the original row. | retained_provider_readback::revive_readback_rules::retained_custody
    pub(super) async fn read_retained_provider_row(
        &self,
        ctx: &OperationContext,
        kind: MajorOpKind,
        status: SandboxStatus,
        evidence: Document,
    ) -> Result<Option<(Sandbox, Document)>, SandboxStoreError> {
        use crate::sandbox::worker::fenced_timeout::{OperationResource, QuiescenceTarget};
        use crate::store::work_schema::sandbox_phase_filter;
        use mongodb::bson::Bson;
        use mongodb::options::ReadConcern;

        let guard = retained_read_guard(
            ctx.resource == OperationResource::Sandbox,
            ctx.lease.op_kind == kind,
            ctx.lease.phase,
        );
        if matches!(guard, RetainedReadGuard::Refused) {
            return Ok(None);
        }
        let phase = sandbox_phase_filter(status.as_str(), ctx, ctx.lease.phase, true)?;
        let deadline = match guard {
            RetainedReadGuard::BeforeDeadline => super::executing_before_deadline(),
            RetainedReadGuard::Refused | RetainedReadGuard::PhaseOnly => doc! {},
        };
        let Some(row) = self
            .sandboxes
            .find_one(doc! {"$and": [phase, evidence, deadline]})
            .read_concern(ReadConcern::majority())
            .await
            .map_err(db_unavailable)?
        else {
            return Ok(None);
        };
        let counter = |field| match row.get(field) {
            None => StoredCounter::Missing,
            Some(Bson::Int32(value)) => StoredCounter::Signed(i64::from(*value)),
            Some(Bson::Int64(value)) => StoredCounter::Signed(*value),
            Some(_) => StoredCounter::InvalidType,
        };
        let target = row
            .get("op_quiescence_target")
            .cloned()
            .and_then(|value| bson::deserialize_from_bson::<QuiescenceTarget>(value).ok());
        if !retained_provider_counters_match(
            counter("op_attempt"),
            counter("runtime_generation"),
            ctx.attempt,
            ctx.runtime_generation,
        ) || !stored_target_matches(
            target.as_ref(),
            &ctx.quiescence_target,
            |recorded, requested| recorded == requested,
        )
        {
            return Ok(None);
        }
        let sandbox = read_sandbox(&row)?;
        match retained_custody(sandbox.in_flight_operation(), &ctx.lease) {
            RetainedCustody::Held(_) => {}
            RetainedCustody::Missing => return Err(SandboxStoreError::Conflict),
            RetainedCustody::Superseded => return Ok(None),
        }
        Ok(Some((sandbox, row)))
    }

    /// Majority read of the current Revive custody after slow effects. The
    /// row keeps every admitted pin and the deadline, and renewal may have
    /// extended the lease that `ctx` carries.
    pub(crate) async fn read_retained_revive_lease(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
        Ok(self
            .read_retained_provider_row(
                ctx,
                MajorOpKind::ReviveSandbox,
                SandboxStatus::Reviving,
                doc! {},
            )
            .await?
            .and_then(|(sandbox, _)| sandbox.in_flight_operation().cloned()))
    }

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
            // Check the fence with the rest of the live operation in one snapshot read.
            let mut predicate = sandbox_phase_filter(
                SandboxStatus::Reviving.as_str(),
                ctx,
                OpExecPhase::Executing,
                true,
            )
            .map_err(ApplyError::Domain)?;
            predicate.insert("$and", [super::executing_before_deadline()]);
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
            verified_revive_source(&sandbox, &row).map_err(ApplyError::Domain)?;
            if sandbox.lifecycle.runtime_generation_high_water != ctx.runtime_generation {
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

fn verified_revive_source<'a>(
    sandbox: &'a Sandbox,
    row: &Document,
) -> Result<&'a RuntimeBinding, SandboxStoreError> {
    sandbox
        .lifecycle
        .suspended_runtime
        .as_deref()
        .filter(|source| row.get_str("runtime_image").ok() == Some(source.runtime_version.as_str()))
        .ok_or(SandboxStoreError::RetainedRuntimeUnverified)
}

#[cfg(test)]
impl MongoSandboxStore {
    pub(crate) fn fixture_verified_revive_source<'a>(
        sandbox: &'a Sandbox,
        row: &Document,
    ) -> Result<&'a RuntimeBinding, SandboxStoreError> {
        verified_revive_source(sandbox, row)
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

// formal: core — Compare the aggregate with only an exact renewed lease substituted. | retained_provider_readback::revive_readback_rules::compared_lease
pub(super) fn retained_snapshot_matches(
    row: &Document,
    expected: &Sandbox,
) -> Result<bool, ApplyError> {
    let actual = read_sandbox(row).map_err(ApplyError::Domain)?;
    let mut expected = expected.clone();
    let lease = compared_lease(expected.operation_lease(), actual.operation_lease()).cloned();
    expected.hydrate_operation_lease(lease);
    Ok(actual == expected)
}

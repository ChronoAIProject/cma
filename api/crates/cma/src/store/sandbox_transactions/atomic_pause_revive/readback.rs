use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::sandbox_transactions::ApplyError;
use crate::store::sandboxes::read_sandbox;
use cma_core_store::retained_provider_readback::{
    check_revive_provider_source, check_revive_publication, decode_revive_dispatch,
    provider_row_matches_target, read_provider_row, verified_revive_source,
    revive_readback_rules::{
        compared_lease, retained_custody, retained_read_guard, retained_target,
        revive_input_generation_matches, revive_input_start_allowed, revive_worktree_assignment_matches,
        RetainedCustody, RetainedReadGuard, RetainedTarget,
    },
};
use cma_core_store::retained_revive_agents::{read_paused_agents, RetainedReviveAgentReadError};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, Sandbox};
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
        check_revive_provider_source(&sandbox, &row, &allocation)?;
        Ok(Some((sandbox, row)))
    }

    /// Majority read of the exact current retained operation, including scalar
    /// phase guards, the original deadline and any forward-only lease renewal.
    // formal: blocked — Compare the decoded target and renewable lease before returning the original row. | MongoDB majority read | cma_core_store::retained_provider_readback::revive_readback_rules::retained_read_guard selects the query, cma_core_store::retained_provider_readback::revive_readback_rules::retained_row_matches checks the decoded target and counters, and cma_core_store::retained_provider_readback::revive_readback_rules::retained_custody checks the lease. | store::sandbox_controls::atomic_pause_revive::command::tests::pause_suspend_replay_qualifies_the_persisted_permit
    pub(super) async fn read_retained_provider_row(
        &self,
        ctx: &OperationContext,
        kind: MajorOpKind,
        status: SandboxStatus,
        evidence: Document,
    ) -> Result<Option<(Sandbox, Document)>, SandboxStoreError> {
        use crate::store::work_schema::sandbox_phase_filter;

        let guard = retained_read_guard(
            &ctx.resource,
            ctx.lease.op_kind,
            kind,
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
        let Some(row) = read_provider_row(&self.sandboxes, phase, evidence, deadline)
            .await
            .map_err(db_unavailable)?
        else {
            return Ok(None);
        };
        let Some(sandbox) = decode_retained_provider_row(&row, ctx)? else {
            return Ok(None);
        };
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
        use crate::store::sandbox_mongo::start_transaction;
        use crate::store::transaction_terminal::GuardedTerminal as _;
        use crate::store::work_schema::sandbox_phase_filter;
        use crate::store::worktrees::read_worktree;

        if !revive_input_start_allowed(&ctx.resource, ctx.lease.op_kind, ctx.lease.phase) {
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
            if !revive_input_generation_matches(
                sandbox.lifecycle.runtime_generation_high_water,
                ctx.runtime_generation,
            ) {
                return Err(corrupt(
                    "Op 7 pins disagree with the retained runtime".into(),
                ));
            }
            let lease =
                bson::deserialize_from_bson(row.get("op_lease").ok_or_else(conflict)?.clone())
                    .map_err(|error| corrupt(error.to_string()))?;
            let credential_renewal =
                ReviveCredentialRenewal::admitted(&row, &sandbox).map_err(ApplyError::Domain)?;
            let tombstones = match row.get("op_revive_dispatch") {
                Some(value) => {
                    decode_revive_dispatch(value)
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
                if !revive_worktree_assignment_matches(
                    worktree.status,
                    worktree.agent_id.as_ref().map(|assigned| assigned.as_str()),
                    agent.id.as_str(),
                ) {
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
        read_paused_agents(
            &self.agents,
            session,
            sandbox.id.as_str(),
            sandbox.owner.as_str(),
            crate::store::agents::read_agent,
        )
        .await
        .map_err(|error| match error {
            RetainedReviveAgentReadError::Domain(error) => ApplyError::Domain(error),
            RetainedReviveAgentReadError::Driver(error) => ApplyError::Driver(error),
        })
    }
}

#[cfg(test)]
impl MongoSandboxStore {
    pub(crate) fn fixture_verified_revive_source<'a>(
        sandbox: &'a Sandbox,
        row: &Document,
    ) -> Result<&'a layer2_core::sandbox::RuntimeBinding, SandboxStoreError> {
        verified_revive_source(sandbox, row)
    }
}

pub(super) fn read_revive_authority(
    row: &Document,
    generation: u64,
    payload_sha256: &str,
) -> Result<(Sandbox, ReviveBatchDispatch), ApplyError> {
    let dispatch = decode_revive_dispatch(row.get("op_revive_dispatch").ok_or_else(conflict)?)
        .map_err(|error| corrupt(error.to_string()))?;
    let sandbox = read_sandbox(row).map_err(ApplyError::Domain)?;
    check_revive_publication(row, &sandbox, &dispatch, generation, payload_sha256)
        .map_err(ApplyError::Domain)?;
    Ok((sandbox, dispatch))
}

// formal: core — Qualify the counters, decoded target and exact renewable lease shared by both read paths. | retained_provider_readback::revive_readback_rules::retained_custody
pub(super) fn decode_retained_provider_row(
    row: &Document,
    ctx: &OperationContext,
) -> Result<Option<Sandbox>, SandboxStoreError> {
    use crate::sandbox::worker::fenced_timeout::QuiescenceTarget;

    let target = row
        .get("op_quiescence_target")
        .cloned()
        .and_then(|value| bson::deserialize_from_bson::<QuiescenceTarget>(value).ok());
    if !provider_row_matches_target(
        row,
        (ctx.attempt, ctx.runtime_generation),
        target.as_ref(),
        &ctx.quiescence_target,
        |recorded, requested| recorded == requested,
    ) {
        return Ok(None);
    }
    let sandbox = read_sandbox(row)?;
    match retained_custody(sandbox.in_flight_operation(), &ctx.lease) {
        RetainedCustody::Held(_) => {}
        RetainedCustody::Missing => return Err(SandboxStoreError::Conflict),
        RetainedCustody::Superseded => return Ok(None),
    }
    Ok(Some(sandbox))
}

// formal: blocked — Compare the aggregate with only an exact renewed lease substituted. | BSON decoding and aggregate equality | cma_core_store::retained_provider_readback::revive_readback_rules::compared_lease selects the lease to substitute before comparing the full decoded Sandbox. | store::sandbox_controls::atomic_pause_revive::command::tests::pause_suspend_replay_qualifies_the_persisted_permit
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

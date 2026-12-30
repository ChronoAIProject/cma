use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::sandbox_transactions::ApplyError;
use crate::store::sandboxes::read_sandbox;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, RuntimeBinding, Sandbox};
use mongodb::bson::{self, doc, Bson, Document};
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
        use crate::sandbox::worker::fenced_timeout::QuiescenceTarget;

        let QuiescenceTarget::Allocation {
            allocation_id,
            claim,
            controller,
        } = &ctx.quiescence_target
        else {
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
            || allocation_id != sandbox.id.as_str()
            || claim.as_ref().is_none_or(|claim| {
                claim.uid != retained_claim.uid
                    || claim.resource_version != retained_claim.resource_version
            })
            || controller
                .as_ref()
                .is_some_and(|controller| controller.uid != native.sandbox_uid)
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
    pub(super) async fn read_retained_provider_row(
        &self,
        ctx: &OperationContext,
        kind: MajorOpKind,
        status: SandboxStatus,
        evidence: Document,
    ) -> Result<Option<(Sandbox, Document)>, SandboxStoreError> {
        use crate::sandbox::worker::fenced_timeout::{OperationResource, QuiescenceTarget};
        use crate::store::work_schema::sandbox_phase_filter;
        use mongodb::options::ReadConcern;

        if ctx.resource != OperationResource::Sandbox
            || ctx.lease.op_kind != kind
            || !matches!(
                ctx.lease.phase,
                OpExecPhase::Executing | OpExecPhase::FencingRollback
            )
        {
            return Ok(None);
        }
        let phase = sandbox_phase_filter(status.as_str(), ctx, ctx.lease.phase, true)?;
        let deadline = if ctx.lease.phase == OpExecPhase::Executing {
            super::executing_before_deadline()
        } else {
            doc! {}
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
        let target = row
            .get("op_quiescence_target")
            .cloned()
            .and_then(|value| bson::deserialize_from_bson::<QuiescenceTarget>(value).ok());
        if !retained_provider_counters_match(&row, ctx.attempt, ctx.runtime_generation)
            || target.as_ref() != Some(&ctx.quiescence_target)
        {
            return Ok(None);
        }
        let sandbox = read_sandbox(&row)?;
        let lease = sandbox
            .in_flight_operation()
            .ok_or(SandboxStoreError::Conflict)?;
        let mut renewed = ctx.lease.clone();
        renewed.lease_until_ms = lease.lease_until_ms;
        if &renewed != lease || lease.lease_until_ms < ctx.lease.lease_until_ms {
            return Ok(None);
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

fn retained_provider_counters_match(
    row: &Document,
    expected_attempt: u32,
    expected_generation: u64,
) -> bool {
    let numeric = |field| match row.get(field) {
        Some(Bson::Int32(value)) => u64::try_from(*value).ok(),
        Some(Bson::Int64(value)) => u64::try_from(*value).ok(),
        _ => None,
    };
    let attempt = if row.contains_key("op_attempt") {
        numeric("op_attempt")
    } else {
        Some(0)
    };
    attempt == Some(u64::from(expected_attempt))
        && numeric("runtime_generation") == Some(expected_generation)
}

#[cfg(test)]
#[test]
fn retained_provider_readback_keeps_original_counter_shape() {
    let current = doc! { "op_attempt": 2_i32, "runtime_generation": 7_i64 };
    assert!(retained_provider_counters_match(&current, 2, 7));
    assert!(!retained_provider_counters_match(&current, 3, 7));
    assert!(!retained_provider_counters_match(&current, 2, 8));
    assert!(retained_provider_counters_match(
        &doc! { "runtime_generation": 7_i32 },
        0,
        7,
    ));
    assert!(!retained_provider_counters_match(&doc! {}, 0, 0));
    for invalid in [
        Bson::Null,
        Bson::Int64(-1),
        Bson::Double(0.0),
        Bson::String("0".into()),
    ] {
        assert!(!retained_provider_counters_match(
            &doc! { "op_attempt": invalid.clone(), "runtime_generation": 7_i64 },
            0,
            7,
        ));
        assert!(!retained_provider_counters_match(
            &doc! { "runtime_generation": invalid },
            0,
            0,
        ));
    }
    assert!(retained_provider_counters_match(
        &doc! { "op_attempt": i64::from(u32::MAX), "runtime_generation": i64::MAX },
        u32::MAX,
        i64::MAX as u64,
    ));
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

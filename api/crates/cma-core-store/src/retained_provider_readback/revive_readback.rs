//! Read the current retained operation and the batch that a Revive reopens.

use super::revive_readback_rules::{
    reopen_deletions, retained_read_guard, revive_generation_pinned, revive_slot_ready,
    ReopenDeletions, RetainedReadGuard,
};
use super::{
    check_revive_provider_source, check_revive_publication, decode_revive_dispatch,
    provider_row_matches, read_provider_row, verified_revive_source, ProviderClaimVersion,
    ReviveAllocation, ReviveBatchDispatch, ReviveCredentialRenewal,
};
use crate::retained_revive_agents::{read_paused_agents, RetainedReviveAgentReadError};
use crate::sandbox_transactions::ApplyError;
use crate::transaction_terminal::{publication::start_transaction, GuardedTerminal as _};
use crate::work_schema::numbered_phase::operation_phase_filter;
use crate::worktrees::read_worktree;
use crate::CoreStore;
use cma_operation_runner::fenced_timeout::{OperationContext, OperationResource, QuiescenceTarget};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, Sandbox, Worktree};
use layer3_adapter::wire::v4::RetainedDirectoryTombstone;
use mongodb::bson::{self, doc, Document};
use mongodb::ClientSession;

/// The row decoders and the pending deletions that the application store owns.
pub trait RetainedReviveRecords: Sync {
    fn decode_sandbox(&self, row: &Document) -> Result<Sandbox, SandboxStoreError>;

    fn decode_agent(&self, row: &Document) -> Result<Agent, SandboxStoreError>;

    /// Read the pending deletions of the retained home on the caller's transaction.
    fn pending_deletions<'a>(
        &'a self,
        session: &'a mut ClientSession,
        sandbox: &'a Sandbox,
        op_fence: u64,
    ) -> BoxFuture<'a, Result<Vec<RetainedDirectoryTombstone>, ApplyError>>;
}

/// One snapshot of everything that a retained Revive reopens.
pub struct RetainedReviveInputs {
    pub lease: ActiveOpLease,
    pub sandbox: Sandbox,
    pub slots: Vec<(Agent, Worktree)>,
    pub tombstones: Vec<RetainedDirectoryTombstone>,
    pub credential_renewal: Option<u64>,
}

// formal: no decision — Return the fixed server-time comparison with the stored deadline.
pub fn executing_before_deadline() -> Document {
    doc! { "$expr": { "$lt": [{ "$toLong": "$$NOW" }, "$op_lease.deadline_at_ms"] } }
}

// formal: no decision — Keep the driver's message in the existing unavailable error.
pub(super) fn db_unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

// formal: no decision — Return the original error of either source.
pub(super) fn domain_error(error: ApplyError) -> SandboxStoreError {
    match error {
        ApplyError::Domain(error) => error,
        ApplyError::Driver(error) => db_unavailable(error),
    }
}

// formal: no decision — Construct the existing conflict.
fn conflict() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}

// formal: no decision — Keep the message in the existing corruption error.
fn corrupt(message: String) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(message))
}

impl CoreStore {
    /// Read the retained source while the current operation excludes any
    /// admitted Resume or reopen. A provider observation is still required.
    // formal: no decision — Request the provider source without any recorded launch evidence.
    pub async fn read_revive_unlaunched_source(
        &self,
        records: &impl RetainedReviveRecords,
        ctx: &OperationContext,
    ) -> Result<Option<Sandbox>, SandboxStoreError> {
        Ok(self
            .read_revive_provider_source(
                records,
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

    /// Read the retained source for the exact allocation that a Revive has pinned.
    // formal: blocked — Read the current Revive row and qualify its source against the pinned allocation. | MongoDB driver, BSON and Sandbox aggregates | Decided by retained_provider_readback::rules::revive_source_authority_matches. | retained_revive_readback::another_operation_is_refused_before_any_read
    pub async fn read_revive_provider_source(
        &self,
        records: &impl RetainedReviveRecords,
        ctx: &OperationContext,
        evidence: Document,
    ) -> Result<Option<(Sandbox, Document)>, SandboxStoreError> {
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
                records,
                ctx,
                MajorOpKind::ReviveSandbox,
                SandboxStatus::Reviving,
                evidence,
            )
            .await?
        else {
            return Ok(None);
        };
        check_revive_provider_source(
            &sandbox,
            &row,
            &ReviveAllocation {
                allocation_id,
                generation: ctx.runtime_generation,
                claim: claim.as_ref().map(|claim| ProviderClaimVersion {
                    uid: &claim.uid,
                    resource_version: &claim.resource_version,
                }),
                controller_uid: controller
                    .as_ref()
                    .map(|controller| controller.uid.as_str()),
            },
        )?;
        Ok(Some((sandbox, row)))
    }

    /// Majority read of the exact current retained operation, including scalar
    /// phase guards, the original deadline and any forward-only lease renewal.
    // formal: blocked — Read one admitted row, then keep it only for the same counters, target and renewed lease. | MongoDB driver, BSON and Sandbox aggregates | Decided by retained_provider_readback::revive_readback_rules::retained_read_guard, retained_provider_readback::rules::retained_provider_counters_match and cma_sandbox_domain::lease::ActiveOpLease::renews. | retained_revive_readback::another_operation_is_refused_before_any_read
    pub async fn read_retained_provider_row(
        &self,
        records: &impl RetainedReviveRecords,
        ctx: &OperationContext,
        kind: MajorOpKind,
        status: SandboxStatus,
        evidence: Document,
    ) -> Result<Option<(Sandbox, Document)>, SandboxStoreError> {
        let guard = retained_read_guard(
            ctx.resource == OperationResource::Sandbox,
            ctx.lease.op_kind == kind,
            ctx.lease.phase,
        );
        if matches!(guard, RetainedReadGuard::Refused) {
            return Ok(None);
        }
        let phase = operation_phase_filter(status.as_str(), ctx, ctx.lease.phase, true)?;
        let deadline = match guard {
            RetainedReadGuard::BeforeDeadline => executing_before_deadline(),
            RetainedReadGuard::Refused | RetainedReadGuard::PhaseOnly => doc! {},
        };
        let Some(row) = read_provider_row(&self.sandboxes(), phase, evidence, deadline)
            .await
            .map_err(db_unavailable)?
        else {
            return Ok(None);
        };
        let target = row
            .get("op_quiescence_target")
            .cloned()
            .and_then(|value| bson::deserialize_from_bson::<QuiescenceTarget>(value).ok());
        if !provider_row_matches(&row, ctx.attempt, ctx.runtime_generation)
            || target.as_ref() != Some(&ctx.quiescence_target)
        {
            return Ok(None);
        }
        let sandbox = records.decode_sandbox(&row)?;
        let lease = sandbox
            .in_flight_operation()
            .ok_or(SandboxStoreError::Conflict)?;
        if !lease.renews(&ctx.lease) {
            return Ok(None);
        }
        Ok(Some((sandbox, row)))
    }

    /// Majority read of the current Revive custody after slow effects. The
    /// row keeps every admitted pin and the deadline, and renewal may have
    /// extended the lease that `ctx` carries.
    // formal: no decision — Return the lease of the current Revive row.
    pub async fn read_retained_revive_lease(
        &self,
        records: &impl RetainedReviveRecords,
        ctx: &OperationContext,
    ) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
        Ok(self
            .read_retained_provider_row(
                records,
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
    // formal: blocked — Read the Sandbox, its Agents and their Worktrees in one snapshot and qualify each. | MongoDB driver, BSON and Sandbox aggregates | Decided by retained_provider_readback::revive_readback_rules::retained_read_guard, retained_provider_readback::revive_readback_rules::revive_generation_pinned, retained_provider_readback::revive_readback_rules::reopen_deletions and retained_provider_readback::revive_readback_rules::revive_slot_ready. | retained_revive_readback::another_operation_is_refused_before_any_read
    pub async fn read_retained_revive_inputs(
        &self,
        records: &impl RetainedReviveRecords,
        ctx: &OperationContext,
    ) -> Result<Option<RetainedReviveInputs>, SandboxStoreError> {
        let guard = retained_read_guard(
            ctx.resource == OperationResource::Sandbox,
            ctx.lease.op_kind == MajorOpKind::ReviveSandbox,
            ctx.lease.phase,
        );
        if !matches!(guard, RetainedReadGuard::BeforeDeadline) {
            return Ok(None);
        }
        let sandboxes = self.sandboxes();
        let worktrees = self.worktree_rows();
        let mut session = sandboxes
            .client()
            .start_session()
            .await
            .map_err(db_unavailable)?;
        start_transaction(&mut session)
            .await
            .map_err(db_unavailable)?;
        let captured = async {
            // Check the fence with the rest of the live operation in one snapshot read.
            let mut predicate = operation_phase_filter(
                SandboxStatus::Reviving.as_str(),
                ctx,
                OpExecPhase::Executing,
                true,
            )
            .map_err(ApplyError::Domain)?;
            predicate.insert("$and", [executing_before_deadline()]);
            let Some(row) = sandboxes
                .find_one(predicate)
                .session(&mut session)
                .await
                .map_err(ApplyError::Driver)?
            else {
                return Ok(None);
            };
            let sandbox = records.decode_sandbox(&row).map_err(ApplyError::Domain)?;
            verified_revive_source(&sandbox, &row).map_err(ApplyError::Domain)?;
            if !revive_generation_pinned(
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
            let tombstones = match reopen_deletions(row.get("op_revive_dispatch")) {
                ReopenDeletions::Dispatched(value) => {
                    decode_revive_dispatch(value)
                        .map_err(|error| corrupt(error.to_string()))?
                        .tombstones
                }
                ReopenDeletions::Pending => {
                    records
                        .pending_deletions(&mut session, &sandbox, ctx.lease.op_fence)
                        .await?
                }
            };
            let agents = self
                .read_paused_revive_agents(records, &sandbox, &mut session)
                .await?;
            let mut slots = Vec::with_capacity(agents.len());
            for agent in agents {
                let row = worktrees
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
                if !revive_slot_ready(
                    worktree.status,
                    worktree.agent_id.as_ref().map(|id| id.as_str()),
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

    /// Read the paused Agents of this Sandbox on the caller's transaction.
    // formal: no decision — Read the bounded roster and return its original errors.
    pub async fn read_paused_revive_agents(
        &self,
        records: &impl RetainedReviveRecords,
        sandbox: &Sandbox,
        session: &mut ClientSession,
    ) -> Result<Vec<Agent>, ApplyError> {
        read_paused_agents(
            &self.agents(),
            session,
            sandbox.id.as_str(),
            sandbox.owner.as_str(),
            |row| records.decode_agent(row),
        )
        .await
        .map_err(|error| match error {
            RetainedReviveAgentReadError::Domain(error) => ApplyError::Domain(error),
            RetainedReviveAgentReadError::Driver(error) => ApplyError::Driver(error),
        })
    }
}

/// Decode the current Revive and qualify its dispatch for this publication.
// formal: blocked — Decode the dispatch before the Sandbox, then qualify both. | BSON and Sandbox aggregates | Decided by retained_provider_readback::rules::revive_publication_matches. | retained_revive_readback::a_revive_publication_needs_its_own_dispatch
pub fn read_revive_authority(
    row: &Document,
    generation: u64,
    payload_sha256: &str,
    decode: impl Fn(&Document) -> Result<Sandbox, SandboxStoreError>,
) -> Result<(Sandbox, ReviveBatchDispatch), ApplyError> {
    let dispatch = decode_revive_dispatch(row.get("op_revive_dispatch").ok_or_else(conflict)?)
        .map_err(|error| corrupt(error.to_string()))?;
    let sandbox = decode(row).map_err(ApplyError::Domain)?;
    check_revive_publication(row, &sandbox, &dispatch, generation, payload_sha256)
        .map_err(ApplyError::Domain)?;
    Ok((sandbox, dispatch))
}

/// Whether the row is the expected Sandbox after zero or more lease renewals.
// formal: blocked — Accept a renewed lease and otherwise require the same Sandbox. | BSON and Sandbox aggregate equality | Decided by cma_sandbox_domain::lease::ActiveOpLease::renews. | retained_revive_readback::a_snapshot_accepts_only_a_renewal_of_its_lease
pub fn retained_snapshot_matches(
    row: &Document,
    expected: &Sandbox,
    decode: impl Fn(&Document) -> Result<Sandbox, SandboxStoreError>,
) -> Result<bool, ApplyError> {
    let actual = decode(row).map_err(ApplyError::Domain)?;
    let mut expected = expected.clone();
    if let (Some(previous), Some(current)) = (expected.operation_lease(), actual.operation_lease())
    {
        if current.renews(previous) {
            expected.hydrate_operation_lease(Some(current.clone()));
        }
    }
    Ok(actual == expected)
}

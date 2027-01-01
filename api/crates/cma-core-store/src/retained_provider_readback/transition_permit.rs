//! Reserve and recover the provider permit of a retained Pause or Revive.

use super::revive_readback::{
    db_unavailable, executing_before_deadline, retained_snapshot_matches, RetainedReviveRecords,
};
use super::revive_readback_rules::{
    retained_custody, retained_read_guard, retained_target, RetainedCustody, RetainedReadGuard,
    RetainedTarget,
};
use super::rules::expected_forward_permit;
use super::settlement::settle_retained_write;
use super::transition_permit_rules::{
    dispatch_open, qualified_permit_route, stored_permit_use, PermitGeneration, PermitPurpose,
    PermitRuntime, StoredPermitUse,
};
use super::{
    check_pause_provider_source, check_provider_permit, check_revive_provider_source,
    check_revive_resume_slot, permit_action, provider_image_matches, provider_row_matches_target,
    read_forward_provider_permit, ExpectedProviderPermit,
};
use crate::guarded::{check_fence, transition_with_fence_where, FenceCheck, TransitionOutcome};
use crate::sandbox_storage::operation_readback::OperationCommitReadback;
use crate::sandbox_transactions::phase_write::store_error;
use crate::sandbox_transactions::{corrupt, ApplyError};
use crate::transaction_terminal::publication::start_transaction;
use crate::work_schema::numbered_phase::operation_phase_filter;
use crate::CoreStore;
use cma_operation_runner::fenced_timeout::{Confirmed, OperationContext, QuiescenceTarget};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{RuntimeBinding, Sandbox};
use layer3_adapter::{RuntimeTransitionAction, RuntimeTransitionPermit};
use mongodb::bson::{self, doc, Document};
use mongodb::ClientSession;

impl CoreStore {
    /// Reconcile a committed Op 7 Resume before a replacement receiver is
    /// published, including after dispatch during executing recovery or rollback.
    // formal: blocked — An open dispatch also requires that no rollback Suspend was reserved. | BSON row and Sandbox aggregate | Decided by retained_provider_readback::transition_permit_rules::dispatch_open and retained_provider_readback::rules::provider_permit_matches. | retained_transition_permit::a_refused_permit_request_reads_no_row
    pub async fn read_revive_resume_replay(
        &self,
        records: &impl RetainedReviveRecords,
        ctx: &OperationContext,
    ) -> Result<Option<RuntimeTransitionPermit>, SandboxStoreError> {
        let mut evidence = doc! {"op_runtime_transition_permit": {"$exists": true}};
        if dispatch_open(ctx.lease.phase) {
            evidence.insert("op_revive_rollback_suspend_permit", doc! {"$exists": false});
        }
        let Some((sandbox, row)) = self
            .read_revive_provider_source(records, ctx, evidence)
            .await?
        else {
            return Ok(None);
        };
        let source = sandbox
            .retained_runtime_binding()
            .ok_or(SandboxStoreError::Conflict)?;
        read_forward_permit(
            ctx,
            &sandbox,
            source,
            &row,
            RuntimeTransitionAction::Resume,
            "revive.resume",
        )
        .map(Some)
    }

    /// Recover the admitted Suspend after the original boot has stopped.
    // formal: blocked — Read the permit only for the retained runtime that this Pause named. | BSON row and Sandbox aggregate | Decided by retained_provider_readback::revive_readback_rules::retained_target, retained_provider_readback::rules::pause_source_authority_matches and retained_provider_readback::rules::provider_permit_matches. | retained_revive_readback::a_target_of_another_operation_reads_no_row
    pub async fn read_pause_suspend_replay(
        &self,
        records: &impl RetainedReviveRecords,
        ctx: &OperationContext,
    ) -> Result<Option<RuntimeTransitionPermit>, SandboxStoreError> {
        let Some(RetainedTarget::Pause(runtime)) = retained_target(
            MajorOpKind::PauseSandbox,
            &ctx.quiescence_target,
            ctx.runtime_generation,
        ) else {
            return Ok(None);
        };
        let Some((sandbox, row)) = self
            .read_retained_provider_row(
                records,
                ctx,
                MajorOpKind::PauseSandbox,
                SandboxStatus::Pausing,
                doc! {"op_runtime_transition_permit": {"$exists": true}},
            )
            .await?
        else {
            return Ok(None);
        };
        let source = check_pause_provider_source(&sandbox, &row, &runtime)?;
        read_forward_permit(
            ctx,
            &sandbox,
            source,
            &row,
            RuntimeTransitionAction::Suspend,
            "pause.suspend",
        )
        .map(Some)
    }

    /// Recover the original provider version or reserve the proposed version
    /// before the first runtime mutation. Only the committed version can be used.
    // formal: no decision — Request the forward permit of this operation.
    pub async fn retained_transition_permit(
        &self,
        records: &(impl RetainedReviveRecords + OperationCommitReadback),
        ctx: &OperationContext,
        expected: &Sandbox,
        proposed: Option<&RuntimeTransitionPermit>,
    ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError> {
        self.retained_permit(records, ctx, expected, proposed, PermitPurpose::Forward)
            .await
    }

    /// Read the retained payer's Sandbox before the same-session credit check.
    // formal: blocked — Read the held Revive and qualify the exact outgoing Resume permit in the caller's snapshot. | MongoDB snapshot and BSON | Decided by retained_provider_readback::revive_readback_rules::retained_read_guard, retained_provider_readback::revive_readback_rules::retained_target, retained_provider_readback::revive_readback_rules::retained_custody and retained_provider_readback::rules::revive_resume_permit_matches. | retained_transition_permit::a_refused_revive_start_reads_no_row
    pub async fn read_revive_resume_start(
        &self,
        records: &impl RetainedReviveRecords,
        ctx: &OperationContext,
        expected: &Sandbox,
        outgoing: &RuntimeTransitionPermit,
        session: &mut ClientSession,
    ) -> Result<Sandbox, SandboxStoreError> {
        if !matches!(
            retained_read_guard(
                &ctx.resource,
                ctx.lease.op_kind,
                MajorOpKind::ReviveSandbox,
                ctx.lease.phase,
            ),
            RetainedReadGuard::BeforeDeadline
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        let Some(RetainedTarget::Revive(allocation)) =
            retained_target(ctx.lease.op_kind, &ctx.quiescence_target, ctx.runtime_generation)
        else {
            return Err(SandboxStoreError::Conflict);
        };
        let phase = operation_phase_filter(
            SandboxStatus::Reviving.as_str(),
            ctx,
            OpExecPhase::Executing,
            true,
        )?;
        let row = self
            .sandboxes()
            .find_one(doc! { "$and": [phase, executing_before_deadline()] })
            .session(session)
            .await
            .map_err(db_unavailable)?
            .ok_or(SandboxStoreError::Conflict)?;
        let target = row
            .get("op_quiescence_target")
            .cloned()
            .and_then(|value| bson::deserialize_from_bson::<QuiescenceTarget>(value).ok());
        if !provider_row_matches_target(
            &row,
            (ctx.attempt, ctx.runtime_generation),
            target.as_ref(),
            &ctx.quiescence_target,
            |recorded, requested| recorded == requested,
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        let parent = records.decode_sandbox(&row)?;
        if !matches!(
            retained_custody(parent.in_flight_operation(), &ctx.lease),
            RetainedCustody::Held(_)
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        if !retained_snapshot_matches(&row, expected, |row| records.decode_sandbox(row))
            .map_err(store_error)?
        {
            return Err(SandboxStoreError::Conflict);
        }
        check_revive_provider_source(&parent, &row, &allocation)?;
        let source = parent
            .retained_runtime_binding()
            .ok_or(SandboxStoreError::Conflict)?;
        let native = parent
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.receipt.as_ref())
            .and_then(|receipt| receipt.native_authority.as_ref())
            .ok_or(SandboxStoreError::Conflict)?;
        let key = ctx.keys().supervisor_operation_key("revive.resume");
        let permit = expected_forward_permit(
            key.as_str(),
            RuntimeTransitionAction::Resume,
            &source.runtime_id,
            source.provision_generation,
            &native.sandbox_uid,
        );
        check_revive_resume_slot(&row, &permit, outgoing)?;
        Ok(parent)
    }

    /// Reserve the Suspend of a replacement receiver while its Revive rolls back.
    // formal: no decision — Request the rollback permit of this operation.
    pub async fn retained_revive_rollback_permit(
        &self,
        records: &(impl RetainedReviveRecords + OperationCommitReadback),
        ctx: &OperationContext,
        expected: &Sandbox,
        proposed: Option<&RuntimeTransitionPermit>,
    ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError> {
        self.retained_permit(
            records,
            ctx,
            expected,
            proposed,
            PermitPurpose::ReviveRollback,
        )
        .await
    }

    // formal: blocked — Reserve or replay exactly one permit under the operation fence, the same Sandbox snapshot and an open deadline. | MongoDB session, BSON and Sandbox aggregate | Decided by retained_provider_readback::transition_permit_rules::qualified_permit_route, retained_provider_readback::transition_permit_rules::dispatch_open, retained_provider_readback::transition_permit_rules::stored_permit_use, retained_provider_readback::rules::provider_permit_matches, retained_provider_readback::settlement_rules::staged_write and retained_provider_readback::settlement_rules::settled_commit. | retained_transition_permit::a_refused_permit_request_reads_no_row
    async fn retained_permit(
        &self,
        records: &(impl RetainedReviveRecords + OperationCommitReadback),
        ctx: &OperationContext,
        expected: &Sandbox,
        proposed: Option<&RuntimeTransitionPermit>,
        purpose: PermitPurpose,
    ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError> {
        let Some(route) = qualified_permit_route(
            &ctx.resource,
            ctx.sandbox_id.as_str(),
            expected.id.as_str(),
            purpose,
            proposed,
            ctx.lease.op_kind,
            ctx.lease.phase,
            (
                ctx.runtime_generation,
                expected.lifecycle.runtime_generation_high_water,
            ),
        ) else {
            return Ok(Confirmed::Superseded);
        };
        let source = match route.source {
            PermitRuntime::Current => expected.runtime.as_ref(),
            PermitRuntime::Suspended => expected.lifecycle.suspended_runtime.as_deref(),
        }
        .ok_or(SandboxStoreError::Conflict)?;
        let controller = expected
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.receipt.as_ref())
            .and_then(|receipt| receipt.native_authority.as_ref())
            .ok_or(SandboxStoreError::Conflict)?;
        let (status, field) = (route.status, route.field);
        let key = ctx.keys().supervisor_operation_key(route.effect);
        let required_permit = ExpectedProviderPermit {
            operation_id: key.as_str(),
            action: route.action,
            runtime_id: &source.runtime_id,
            generation: match route.generation {
                PermitGeneration::Source => source.provision_generation,
                PermitGeneration::Operation => Some(ctx.runtime_generation),
            },
            controller_uid: &controller.sandbox_uid,
        };
        let validate = |permit: &RuntimeTransitionPermit| {
            check_provider_permit(permit, &required_permit).map_err(ApplyError::Domain)
        };
        let sandboxes = self.sandboxes();
        let mut session = self
            .database()
            .client()
            .start_session()
            .await
            .map_err(db_unavailable)?;
        start_transaction(&mut session)
            .await
            .map_err(db_unavailable)?;
        let staged = async {
            let id = ctx.resource_id();
            match check_fence(&sandboxes, &mut session, id, ctx.lease.op_fence).await? {
                FenceCheck::Current => {}
                FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
                FenceCheck::Superseded => return Ok(Confirmed::Superseded),
            }
            let mut predicate = permit_filter(status, ctx).map_err(ApplyError::Domain)?;
            let Some(row) = sandboxes
                .find_one(predicate.clone())
                .session(&mut session)
                .await
                .map_err(ApplyError::Driver)?
            else {
                return Ok(Confirmed::Superseded);
            };
            if !retained_snapshot_matches(&row, expected, |row| records.decode_sandbox(row))? {
                return Ok(Confirmed::Superseded);
            }
            if !provider_image_matches(&row, &source.runtime_version) {
                return Err(corrupt(
                    "transition image disagrees with the retained runtime",
                ));
            }
            let value = row.get(field);
            let stored = value
                .map(|value| bson::deserialize_from_bson::<RuntimeTransitionPermit>(value.clone()))
                .transpose()
                .map_err(corrupt)?;
            if let Some(permit) = &stored {
                validate(permit)?;
            }
            // The original forward mutation is immutable. After it is
            // fenced, rollback may observe a newer status version of
            // the same running successor. Validate both identities.
            match stored_permit_use(purpose, stored.as_ref(), proposed, |current, next| {
                current == next
            }) {
                StoredPermitUse::Replay => return Ok(Confirmed::Replayed(stored)),
                StoredPermitUse::Reserve => {}
                StoredPermitUse::Replace => {
                    predicate.insert(field, value.cloned());
                }
            }
            let Some(permit) = proposed else {
                return Ok(Confirmed::Replayed(stored));
            };
            validate(permit)?;
            let encoded = bson::serialize_to_bson(permit).map_err(corrupt)?;
            let outcome = transition_with_fence_where(
                &sandboxes,
                &mut session,
                id,
                ctx.lease.op_fence,
                status.as_str(),
                predicate,
                doc! {"$set": {field: encoded}},
            )
            .await?;
            Ok(match outcome {
                TransitionOutcome::Applied => Confirmed::Applied(Some(permit.clone())),
                TransitionOutcome::StaleFence => Confirmed::StaleFence,
                TransitionOutcome::Superseded => Confirmed::Superseded,
            })
        }
        .await;
        settle_retained_write(records, &mut session, staged, |permit| {
            let mut replay = permit_filter(status, ctx)?;
            replay.insert(
                field,
                bson::serialize_to_bson(permit)
                    .map_err(|err| SandboxStoreError::Corrupt(err.to_string()))?,
            );
            Ok(replay)
        })
        .await
    }
}

/// Select the held operation. An open dispatch also ends at its deadline.
// formal: core — Add the server-time deadline only while the operation may still dispatch. | BSON Document | The rule selects whether the deadline term is added. | retained_provider_readback::transition_permit_rules::dispatch_open
fn permit_filter(
    status: SandboxStatus,
    ctx: &OperationContext,
) -> Result<Document, SandboxStoreError> {
    let mut filter = operation_phase_filter(status.as_str(), ctx, ctx.lease.phase, true)?;
    if dispatch_open(ctx.lease.phase) {
        filter.insert("$and", [executing_before_deadline()]);
    }
    Ok(filter)
}

// formal: blocked — Require the retained controller before the permit is qualified. | BSON row and Sandbox aggregate | Decided by retained_provider_readback::rules::provider_permit_matches. | retained_provider_readback::retained_forward_permit_binds_provider_authority
fn read_forward_permit(
    ctx: &OperationContext,
    sandbox: &Sandbox,
    source: &RuntimeBinding,
    row: &Document,
    action: RuntimeTransitionAction,
    effect: &str,
) -> Result<RuntimeTransitionPermit, SandboxStoreError> {
    let native = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.receipt.as_ref())
        .and_then(|receipt| receipt.native_authority.as_ref())
        .ok_or(SandboxStoreError::Conflict)?;
    let key = ctx.keys().supervisor_operation_key(effect);
    read_forward_provider_permit(
        row,
        &ExpectedProviderPermit {
            operation_id: key.as_str(),
            action: permit_action(action),
            runtime_id: &source.runtime_id,
            generation: source.provision_generation,
            controller_uid: &native.sandbox_uid,
        },
    )
}

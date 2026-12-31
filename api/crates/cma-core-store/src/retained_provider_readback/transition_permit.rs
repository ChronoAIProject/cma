//! Reserve and recover the provider permit of a retained Pause or Revive.

use super::revive_readback::{
    db_unavailable, domain_error, executing_before_deadline, retained_snapshot_matches,
    RetainedReviveRecords,
};
use super::transition_permit_rules::{
    dispatch_open, retained_permit_request, retained_permit_route, stored_permit_use,
    PermitGeneration, PermitPurpose, PermitRuntime, StoredPermitUse,
};
use super::{
    check_pause_provider_source, check_provider_permit, permit_action, provider_image_matches,
    read_forward_provider_permit, ExpectedProviderPermit, PauseReplayTarget,
};
use crate::guarded::{check_fence, transition_with_fence_where, FenceCheck, TransitionOutcome};
use crate::sandbox_storage::operation_readback::OperationCommitReadback;
use crate::sandbox_transactions::{corrupt, ApplyError};
use crate::transaction_terminal::publication::{
    commit_transaction, start_transaction, CommitOutcome,
};
use crate::transaction_terminal::GuardedTerminal as _;
use crate::work_schema::numbered_phase::operation_phase_filter;
use crate::CoreStore;
use cma_operation_runner::fenced_timeout::{
    Confirmed, OperationContext, OperationResource, QuiescenceTarget,
};
use layer2_core::sandbox::lifecycle::{MajorOpKind, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{RuntimeBinding, Sandbox};
use layer3_adapter::{RuntimeTransitionAction, RuntimeTransitionPermit};
use mongodb::bson::{self, doc, Document};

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
    // formal: blocked — Read the permit only for the retained runtime that this Pause named. | BSON row and Sandbox aggregate | Decided by retained_provider_readback::rules::pause_source_authority_matches and retained_provider_readback::rules::provider_permit_matches. | retained_transition_permit::a_refused_permit_request_reads_no_row
    pub async fn read_pause_suspend_replay(
        &self,
        records: &impl RetainedReviveRecords,
        ctx: &OperationContext,
    ) -> Result<Option<RuntimeTransitionPermit>, SandboxStoreError> {
        let QuiescenceTarget::RetainedRuntime {
            runtime_id,
            boot_id,
            home_identity,
        } = &ctx.quiescence_target
        else {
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
        let source = check_pause_provider_source(
            &sandbox,
            &row,
            &PauseReplayTarget {
                runtime_id,
                boot_id,
                home_identity,
                generation: ctx.runtime_generation,
            },
        )?;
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

    // formal: blocked — Reserve or replay exactly one permit under the operation fence, the same Sandbox snapshot and an open deadline. | MongoDB session, BSON and Sandbox aggregate | Decided by retained_provider_readback::transition_permit_rules::retained_permit_route, retained_provider_readback::transition_permit_rules::retained_permit_request, retained_provider_readback::transition_permit_rules::dispatch_open, retained_provider_readback::transition_permit_rules::stored_permit_use and retained_provider_readback::rules::provider_permit_matches. | retained_transition_permit::a_refused_permit_request_reads_no_row
    async fn retained_permit(
        &self,
        records: &(impl RetainedReviveRecords + OperationCommitReadback),
        ctx: &OperationContext,
        expected: &Sandbox,
        proposed: Option<&RuntimeTransitionPermit>,
        purpose: PermitPurpose,
    ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError> {
        let Some(route) = retained_permit_route(
            purpose,
            ctx.lease.op_kind,
            ctx.lease.phase,
            ctx.runtime_generation == expected.lifecycle.runtime_generation_high_water,
        ) else {
            return Ok(Confirmed::Superseded);
        };
        if !retained_permit_request(
            ctx.resource == OperationResource::Sandbox,
            ctx.sandbox_id == expected.id,
            purpose,
            proposed.is_some(),
            ctx.lease.phase,
        ) {
            return Ok(Confirmed::Superseded);
        }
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
            let same = proposed.map(|next| stored.as_ref() == Some(next));
            match stored_permit_use(purpose, stored.is_some(), same) {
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
        match staged {
            Ok(Confirmed::Applied(permit)) => match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(Confirmed::Applied(permit)),
                CommitOutcome::Unknown(error) => {
                    let mut replay = permit_filter(status, ctx)?;
                    replay.insert(
                        field,
                        bson::serialize_to_bson(&permit)
                            .map_err(|err| SandboxStoreError::Corrupt(err.to_string()))?,
                    );
                    records
                        .read_operation_commit(&session, replay, error)
                        .await?;
                    Ok(Confirmed::Replayed(permit))
                }
                CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                    Err(db_unavailable(error))
                }
            },
            outcome => {
                session.abort_guarded().await.map_err(db_unavailable)?;
                outcome.map_err(domain_error)
            }
        }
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

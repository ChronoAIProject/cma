//! Bind one reopened batch to its replacement receiver before it is sent.

use super::revive_dispatch_rules::{
    dispatch_is_retained, dispatched_pair, lower_hex_32, revive_dispatch_authorized,
    revive_dispatch_request, stored_dispatch, ReviveDispatchFacts, StoredDispatch,
};
use super::revive_readback::{
    db_unavailable, executing_before_deadline, retained_snapshot_matches, RetainedReviveRecords,
};
use super::revive_readback_rules::{
    retained_custody, retained_read_guard, RetainedCustody, RetainedReadGuard,
};
use super::settlement::settle_retained_write;
use super::{
    check_provider_permit, decode_revive_dispatch, encode_revive_dispatch, permit_action,
    ExpectedProviderPermit, ReviveBatchDispatch,
};
use crate::guarded::{check_fence, transition_with_fence_where, FenceCheck, TransitionOutcome};
use crate::rules::lower_hex_64;
use crate::sandbox_storage::operation_readback::OperationCommitReadback;
use crate::sandbox_transactions::operation_phase_rules::confirmed_transition;
use crate::sandbox_transactions::{conflict, corrupt, ApplyError};
use crate::transaction_terminal::publication::start_transaction;
use crate::work_schema::numbered_phase::operation_phase_filter;
use crate::CoreStore;
use cma_kit_mongo::signed;
use cma_operation_runner::fenced_timeout::{Confirmed, OperationContext, OperationResource};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use layer3_adapter::{RuntimeStatus, RuntimeTransitionAction, RuntimeTransitionPermit};
use mongodb::bson::{self, doc, Document};
use mongodb::options::ReadConcern;
use mongodb::ClientSession;

impl CoreStore {
    /// Read a persisted replacement receiver only under the live Op 7 attempt.
    /// The caller must still challenge the observed boot and recheck custody.
    // formal: blocked — Read the dispatched row only for an executing Revive before its deadline. | MongoDB driver and BSON | Decided by retained_provider_readback::revive_readback_rules::retained_read_guard and retained_provider_readback::revive_dispatch_rules::revive_dispatch_authorized. | retained_revive_dispatch::only_an_executing_revive_reads_its_dispatch
    pub async fn read_revive_receiver_dispatch(
        &self,
        records: &impl RetainedReviveRecords,
        ctx: &OperationContext,
    ) -> Result<Option<ReviveBatchDispatch>, SandboxStoreError> {
        let guard = retained_read_guard(
            &ctx.resource,
            ctx.lease.op_kind,
            MajorOpKind::ReviveSandbox,
            ctx.lease.phase,
        );
        if !matches!(guard, RetainedReadGuard::BeforeDeadline) {
            return Ok(None);
        }
        let phase = reviving_filter(ctx)?;
        let Some(row) = self
            .sandboxes()
            .find_one(doc! {
                "$and": [
                    phase,
                    executing_before_deadline(),
                    {"op_revive_dispatch": {"$exists": true},
                     "op_runtime_transition_permit": {"$exists": true}},
                ],
            })
            .read_concern(ReadConcern::majority())
            .await
            .map_err(db_unavailable)?
        else {
            return Ok(None);
        };
        revive_dispatch_from_row(ctx, &row, |row| records.decode_sandbox(row))
    }

    /// Confirm the batch binding in Mongo before the worker sends it. A lost
    /// Mongo response yields a retry, which reuses the same durable dispatch.
    // formal: blocked — Send only a confirmed dispatch of this Sandbox and generation. | MongoDB session and runtime status | Decided by retained_provider_readback::revive_dispatch_rules::revive_dispatch_request, sandbox_transactions::operation_phase_rules::confirmed_transition, retained_provider_readback::settlement_rules::staged_write and retained_provider_readback::settlement_rules::settled_commit. | unanswered_reads::an_unread_sandbox_records_no_dispatch
    pub async fn confirm_revive_batch_dispatch(
        &self,
        records: &(impl RetainedReviveRecords + OperationCommitReadback),
        ctx: &OperationContext,
        sandbox: &Sandbox,
        observed: &RuntimeStatus,
        dispatch: &ReviveBatchDispatch,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        if !revive_dispatch_request(
            ctx.resource == OperationResource::Sandbox,
            ctx.sandbox_id == sandbox.id,
            observed.sandbox_id == sandbox.id.as_str(),
            ctx.runtime_generation,
            observed.generation,
        ) {
            return Ok(Confirmed::Superseded);
        }
        let mut session = self
            .database()
            .client()
            .start_session()
            .await
            .map_err(db_unavailable)?;
        start_transaction(&mut session)
            .await
            .map_err(db_unavailable)?;
        let staged = self
            .stage_revive_batch(records, &mut session, sandbox, ctx, dispatch)
            .await
            .map(confirmed_transition);
        settle_retained_write(records, &mut session, staged, |()| {
            let mut replay = reviving_filter(ctx)?;
            replay.insert("$and", [executing_before_deadline()]);
            replay.insert(
                "op_revive_dispatch",
                encode_revive_dispatch(dispatch)
                    .map_err(|err| SandboxStoreError::Corrupt(err.to_string()))?,
            );
            Ok(replay)
        })
        .await
    }

    /// Record the exact runtime and batch before network dispatch. A caller may
    /// send the batch only after this transaction's write is confirmed and must
    /// abort the transaction on error.
    // formal: blocked — Record one dispatch under the current fence, the open deadline and the same Sandbox snapshot. | MongoDB session, BSON and Sandbox aggregate | Decided by retained_provider_readback::revive_dispatch_rules::revive_dispatch_authorized and retained_provider_readback::revive_dispatch_rules::stored_dispatch. | unanswered_reads::an_unread_sandbox_records_no_dispatch
    pub async fn stage_revive_batch(
        &self,
        records: &impl RetainedReviveRecords,
        session: &mut ClientSession,
        sandbox: &Sandbox,
        ctx: &OperationContext,
        dispatch: &ReviveBatchDispatch,
    ) -> Result<TransitionOutcome, ApplyError> {
        let lease = &ctx.lease;
        let id = sandbox.id.as_str();
        match check_fence(&self.sandboxes(), session, id, lease.op_fence).await? {
            FenceCheck::Current => {}
            FenceCheck::StaleFence => return Ok(TransitionOutcome::StaleFence),
            FenceCheck::Superseded => return Ok(TransitionOutcome::Superseded),
        }
        let Some(source) = sandbox.lifecycle.suspended_runtime.as_ref() else {
            return Ok(TransitionOutcome::Superseded);
        };
        if !dispatch_authorized(ctx, sandbox, dispatch) {
            return Ok(TransitionOutcome::Superseded);
        }
        let authority = reviving_filter(ctx).map_err(ApplyError::Domain)?;
        let predicate = doc! { "$and": [
            authority,
            executing_before_deadline(),
            doc! {
                "owner": sandbox.owner.as_str(),
                "revision": signed(sandbox.revision, "Sandbox revision").map_err(corrupt)?,
                "runtime_image": &source.runtime_version,
            },
        ] };
        let Some(row) = self
            .sandboxes()
            .find_one(predicate.clone())
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
        else {
            return Ok(TransitionOutcome::Superseded);
        };
        if !retained_snapshot_matches(&row, sandbox, |row| records.decode_sandbox(row))? {
            return Ok(TransitionOutcome::Superseded);
        }
        let serialized = encode_revive_dispatch(dispatch).map_err(corrupt)?;
        let existing = row.get("op_revive_dispatch");
        match stored_dispatch(existing.map(|existing| *existing == serialized)) {
            StoredDispatch::Record => {}
            StoredDispatch::Recorded => return Ok(TransitionOutcome::Applied),
            StoredDispatch::Conflict => return Err(conflict()),
        }
        let recorded = transition_with_fence_where(
            &self.sandboxes(),
            session,
            id,
            lease.op_fence,
            SandboxStatus::Reviving.as_str(),
            predicate,
            doc! { "$set": { "op_revive_dispatch": serialized } },
        )
        .await?;
        Ok(recorded)
    }
}

/// Return the dispatch of this row only when it still authorizes its receiver.
// formal: blocked — A row without a dispatch or permit, or under another lease, has no receiver. A dispatch that no longer matches is a conflict. | BSON row and Sandbox aggregate | Decided by retained_provider_readback::revive_dispatch_rules::dispatched_pair, retained_provider_readback::revive_readback_rules::retained_custody, cma_sandbox_domain::home_recovery::retained_runtime, cma_sandbox_domain::home_recovery::revive_holds_home, cma_sandbox_domain::home_recovery::unpublished_runtime_stopped, cma_sandbox_domain::home_recovery::home_recovery_valid, retained_provider_readback::revive_dispatch_rules::dispatch_is_retained and retained_provider_readback::rules::provider_permit_matches. | retained_revive_dispatch::a_row_needs_both_its_dispatch_and_its_permit
pub fn revive_dispatch_from_row(
    ctx: &OperationContext,
    row: &Document,
    decode: impl Fn(&Document) -> Result<Sandbox, SandboxStoreError>,
) -> Result<Option<ReviveBatchDispatch>, SandboxStoreError> {
    let Some((dispatch, permit)) = dispatched_pair(
        row.get("op_revive_dispatch"),
        row.get("op_runtime_transition_permit"),
    ) else {
        return Ok(None);
    };
    let sandbox = decode(row)?;
    let current = match retained_custody(sandbox.in_flight_operation(), &ctx.lease) {
        RetainedCustody::Held(current) => current,
        RetainedCustody::Missing => return Err(SandboxStoreError::Conflict),
        RetainedCustody::Superseded => return Ok(None),
    };
    let decode_error = |error: bson::error::Error| SandboxStoreError::Corrupt(error.to_string());
    let dispatch = decode_revive_dispatch(dispatch).map_err(decode_error)?;
    let permit: RuntimeTransitionPermit =
        bson::deserialize_from_bson(permit.clone()).map_err(decode_error)?;
    let source = sandbox
        .retained_runtime_binding()
        .ok_or(SandboxStoreError::Conflict)?;
    let recovery = sandbox
        .retained_home_recovery()
        .ok_or(SandboxStoreError::Conflict)?;
    sandbox
        .verify_revive_home(recovery, current)
        .map_err(|_| SandboxStoreError::Conflict)?;
    let native = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.receipt.as_ref())
        .and_then(|receipt| receipt.native_authority.as_ref())
        .ok_or(SandboxStoreError::Conflict)?;
    if !dispatch_is_retained(
        &dispatch_facts(ctx, &sandbox, &dispatch),
        row.get_str("runtime_image").ok(),
        &source.runtime_version,
    ) {
        return Err(SandboxStoreError::Conflict);
    }
    let key = ctx.keys().supervisor_operation_key("revive.resume");
    check_provider_permit(
        &permit,
        &ExpectedProviderPermit {
            operation_id: key.as_str(),
            action: permit_action(RuntimeTransitionAction::Resume),
            runtime_id: &source.runtime_id,
            generation: source.provision_generation,
            controller_uid: &native.sandbox_uid,
        },
    )?;
    Ok(Some(dispatch))
}

// formal: no decision — Select the held Revive while it executes.
fn reviving_filter(ctx: &OperationContext) -> Result<Document, SandboxStoreError> {
    operation_phase_filter(
        SandboxStatus::Reviving.as_str(),
        ctx,
        OpExecPhase::Executing,
        true,
    )
}

// formal: core — Judge the observed facts of this dispatch. | retained_provider_readback::revive_dispatch_rules::revive_dispatch_authorized
fn dispatch_authorized(
    ctx: &OperationContext,
    sandbox: &Sandbox,
    dispatch: &ReviveBatchDispatch,
) -> bool {
    revive_dispatch_authorized(&dispatch_facts(ctx, sandbox, dispatch))
}

// formal: blocked — Observe the retained runtime, home and digests of this dispatch. | Sandbox aggregate | lower_hex_32 and lower_hex_64 judge the observed digests. The facts are judged by retained_provider_readback::revive_dispatch_rules::revive_dispatch_authorized and retained_provider_readback::revive_dispatch_rules::dispatch_is_retained. | retained_revive_dispatch::a_batch_goes_only_to_a_new_boot_of_the_retained_runtime
fn dispatch_facts<'a>(
    ctx: &OperationContext,
    sandbox: &'a Sandbox,
    dispatch: &'a ReviveBatchDispatch,
) -> ReviveDispatchFacts<'a> {
    let source = sandbox.lifecycle.suspended_runtime.as_deref();
    ReviveDispatchFacts {
        kind: ctx.lease.op_kind,
        phase: ctx.lease.phase,
        status: sandbox.status,
        same_sandbox: ctx.sandbox_id == sandbox.id,
        owner_epoch: ctx.owner_epoch,
        generation: ctx.runtime_generation,
        newest_generation: sandbox.lifecycle.runtime_generation_high_water,
        boot_is_exact: lower_hex_32(dispatch.boot_id.as_bytes()),
        payload_is_exact: lower_hex_64(dispatch.payload_sha256.as_bytes()),
        runtime: &dispatch.runtime_id,
        retained_runtime: source.map(|source| source.runtime_id.as_str()),
        boot: &dispatch.boot_id,
        stopped_boot: source.and_then(|source| source.boot_id.as_deref()),
        home: &dispatch.home_identity,
        retained_home: sandbox
            .retained_home_recovery()
            .map(|home| home.home_identity.as_str()),
    }
}

use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::sandbox_mongo::{signed, MongoSandboxStore};
use crate::store::sandbox_transactions::ApplyError;
use crate::store::sandboxes::read_sandbox;
use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, TransitionOutcome,
};
use cma_core_store::retained_provider_readback::{
    check_provider_permit, decode_revive_dispatch, encode_revive_dispatch, permit_action,
    provider_image_matches, ExpectedProviderPermit,
};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use layer3_adapter::wire::v4::RetainedDirectoryTombstone;
use mongodb::bson::{self, doc};
use mongodb::options::ReadConcern;
use mongodb::ClientSession;

use super::{
    conflict, corrupt, db_unavailable, executing_before_deadline, guarded_error,
    ReviveBatchDispatch,
};
use cma_core_store::retained_provider_readback::revive_readback::retained_snapshot_matches;

impl MongoSandboxStore {
    /// Read a persisted replacement receiver only under the live Op 7 attempt.
    /// The caller must still challenge the observed boot and recheck custody.
    pub(crate) async fn read_revive_receiver_dispatch(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<ReviveBatchDispatch>, SandboxStoreError> {
        use crate::sandbox::worker::fenced_timeout::OperationResource;

        if ctx.resource != OperationResource::Sandbox
            || ctx.lease.op_kind != MajorOpKind::ReviveSandbox
            || ctx.lease.phase != OpExecPhase::Executing
        {
            return Ok(None);
        }
        let phase = crate::store::work_schema::sandbox_phase_filter(
            SandboxStatus::Reviving.as_str(),
            ctx,
            OpExecPhase::Executing,
            true,
        )?;
        let Some(row) = self
            .sandboxes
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
        Self::revive_dispatch_from_row(ctx, &row)
    }

    pub(crate) fn revive_dispatch_from_row(
        ctx: &OperationContext,
        row: &mongodb::bson::Document,
    ) -> Result<Option<ReviveBatchDispatch>, SandboxStoreError> {
        use crate::store::sandboxes::read_sandbox;
        use layer3_adapter::{RuntimeTransitionAction, RuntimeTransitionPermit};
        if !row.contains_key("op_revive_dispatch")
            || !row.contains_key("op_runtime_transition_permit")
        {
            return Ok(None);
        }
        let sandbox = read_sandbox(row)?;
        let current = sandbox
            .in_flight_operation()
            .ok_or(SandboxStoreError::Conflict)?;
        if !current.renews(&ctx.lease) {
            return Ok(None);
        }
        let decode_error =
            |error: mongodb::bson::error::Error| SandboxStoreError::Corrupt(error.to_string());
        let dispatch = decode_revive_dispatch(
            row.get("op_revive_dispatch")
                .ok_or(SandboxStoreError::Conflict)?,
        )
        .map_err(decode_error)?;
        let permit: RuntimeTransitionPermit = bson::deserialize_from_bson(
            row.get("op_runtime_transition_permit")
                .cloned()
                .ok_or(SandboxStoreError::Conflict)?,
        )
        .map_err(decode_error)?;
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
        if !valid_revive_dispatch(ctx, &sandbox, &dispatch)
            || !provider_image_matches(row, &source.runtime_version)
        {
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

    /// Confirm the batch binding in Mongo before the worker sends it. A lost
    /// Mongo response yields a retry, which reuses the same durable dispatch.
    pub(crate) async fn confirm_revive_batch_dispatch(
        &self,
        ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
        sandbox: &Sandbox,
        runtime: &layer3_adapter::RuntimeHandle,
        observed: &layer3_adapter::RuntimeStatus,
        payload_sha256: &str,
        tombstones: &[RetainedDirectoryTombstone],
    ) -> Result<crate::sandbox::worker::fenced_timeout::Confirmed<()>, SandboxStoreError> {
        use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationResource};
        use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
        use crate::store::transaction_terminal::GuardedTerminal as _;
        use crate::store::work_schema::sandbox_phase_filter;

        if ctx.resource != OperationResource::Sandbox
            || ctx.sandbox_id != sandbox.id
            || ctx.runtime_generation != observed.generation
            || observed.sandbox_id != sandbox.id.as_str()
        {
            return Ok(Confirmed::Superseded);
        }
        let dispatch = ReviveBatchDispatch {
            runtime_id: runtime.0.clone(),
            boot_id: observed.boot_id.clone(),
            home_identity: observed.home_identity.clone(),
            payload_sha256: payload_sha256.to_owned(),
            tombstones: tombstones.to_vec(),
        };
        let unavailable =
            |error: mongodb::error::Error| SandboxStoreError::Unavailable(error.to_string());
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        let staged = self
            .stage_revive_batch(&mut session, sandbox, ctx, &dispatch)
            .await;
        match staged {
            Ok(TransitionOutcome::Applied) => match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(Confirmed::Applied(())),
                CommitOutcome::Unknown(error) => {
                    let mut replay = sandbox_phase_filter(
                        SandboxStatus::Reviving.as_str(),
                        ctx,
                        OpExecPhase::Executing,
                        true,
                    )?;
                    replay.insert("$and", [executing_before_deadline()]);
                    replay.insert(
                        "op_revive_dispatch",
                        encode_revive_dispatch(&dispatch)
                            .map_err(|err| SandboxStoreError::Corrupt(err.to_string()))?,
                    );
                    self.read_sandbox_operation_commit(&session, replay, error)
                        .await?;
                    Ok(Confirmed::Replayed(()))
                }
                CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                    Err(unavailable(error))
                }
            },
            outcome => {
                session.abort_guarded().await.map_err(unavailable)?;
                match outcome {
                    Ok(TransitionOutcome::StaleFence) => Ok(Confirmed::StaleFence),
                    Ok(TransitionOutcome::Superseded) => Ok(Confirmed::Superseded),
                    Err(ApplyError::Domain(error)) => Err(error),
                    Err(ApplyError::Driver(error)) => Err(unavailable(error)),
                    Ok(TransitionOutcome::Applied) => unreachable!("the staged success commits"),
                }
            }
        }
    }

    /// Record the exact runtime and batch before network dispatch. A caller may
    /// send the batch only after this transaction's write is confirmed and must
    /// abort the transaction on error.
    pub(in crate::store) async fn stage_revive_batch(
        &self,
        session: &mut ClientSession,
        sandbox: &Sandbox,
        ctx: &OperationContext,
        dispatch: &ReviveBatchDispatch,
    ) -> Result<TransitionOutcome, ApplyError> {
        use crate::store::work_schema::sandbox_phase_filter;

        let lease = &ctx.lease;
        let id = sandbox.id.as_str();
        match check_fence(&self.sandboxes, session, id, lease.op_fence)
            .await
            .map_err(guarded_error)?
        {
            FenceCheck::Current => {}
            FenceCheck::StaleFence => return Ok(TransitionOutcome::StaleFence),
            FenceCheck::Superseded => return Ok(TransitionOutcome::Superseded),
        }
        let Some(source) = sandbox.lifecycle.suspended_runtime.as_ref() else {
            return Ok(TransitionOutcome::Superseded);
        };
        if !valid_revive_dispatch(ctx, sandbox, dispatch) {
            return Ok(TransitionOutcome::Superseded);
        }
        let authority = sandbox_phase_filter(
            SandboxStatus::Reviving.as_str(),
            ctx,
            OpExecPhase::Executing,
            true,
        )
        .map_err(ApplyError::Domain)?;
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
            .sandboxes
            .find_one(predicate.clone())
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
        else {
            return Ok(TransitionOutcome::Superseded);
        };
        if !retained_snapshot_matches(&row, sandbox, read_sandbox)? {
            return Ok(TransitionOutcome::Superseded);
        }
        let serialized =
            encode_revive_dispatch(dispatch).map_err(|error| corrupt(error.to_string()))?;
        if let Some(existing) = row.get("op_revive_dispatch") {
            return if existing == &serialized {
                Ok(TransitionOutcome::Applied)
            } else {
                Err(conflict())
            };
        }
        transition_with_fence_where(
            &self.sandboxes,
            session,
            id,
            lease.op_fence,
            SandboxStatus::Reviving.as_str(),
            predicate,
            doc! { "$set": { "op_revive_dispatch": serialized } },
        )
        .await
        .map_err(guarded_error)
    }
}

fn valid_revive_dispatch(
    ctx: &OperationContext,
    sandbox: &Sandbox,
    dispatch: &ReviveBatchDispatch,
) -> bool {
    let Some(source) = sandbox.lifecycle.suspended_runtime.as_ref() else {
        return false;
    };
    let valid_digest = |value: &str, length| {
        value.len() == length
            && value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    };
    ctx.lease.op_kind == MajorOpKind::ReviveSandbox
        && ctx.lease.phase == OpExecPhase::Executing
        && sandbox.status == SandboxStatus::Reviving
        && ctx.sandbox_id == sandbox.id
        && ctx.runtime_generation == sandbox.lifecycle.runtime_generation_high_water
        && ctx.owner_epoch != 0
        && ctx.runtime_generation != 0
        && valid_digest(&dispatch.boot_id, 32)
        && valid_digest(&dispatch.payload_sha256, 64)
        && source.runtime_id == dispatch.runtime_id
        && source.boot_id.as_ref() != Some(&dispatch.boot_id)
        && sandbox
            .retained_home_recovery()
            .is_some_and(|home| home.home_identity == dispatch.home_identity)
}

#[cfg(test)]
#[path = "dispatch_grant_tests.rs"]
mod grant_tests;

#[cfg(test)]
async fn prepared_dispatch_fixture() -> (
    mongodb::Client,
    String,
    MongoSandboxStore,
    Sandbox,
    OperationContext,
    ReviveBatchDispatch,
    layer3_adapter::RuntimeTransitionPermit,
) {
    use crate::sandbox::worker::fenced_timeout::Confirmed;
    use crate::store::sandbox_maintenance::mongo_integration_tests::database;
    use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
    use layer3_adapter::{RuntimeHandle, RuntimeTransitionAction, RuntimeTransitionPermit};

    let (client, name, store) = database().await;
    let at = layer2_core::now_rfc3339();
    let target = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let (sandbox, _) = store.admit_retained_reopen_slots(&at, &target, None).await;
    let ctx = store
        .read_admitted_sandbox_operation(
            &sandbox.id,
            layer2_core::sandbox_shard_id(sandbox.id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    let source = sandbox.retained_runtime_binding().unwrap();
    let recovery = sandbox.retained_home_recovery().unwrap();
    let dispatch = ReviveBatchDispatch {
        runtime_id: source.runtime_id.clone(),
        boot_id: "b".repeat(32),
        home_identity: recovery.home_identity.clone(),
        payload_sha256: "c".repeat(64),
        tombstones: Vec::new(),
    };
    assert_eq!(
        store.read_revive_receiver_dispatch(&ctx).await.unwrap(),
        None
    );
    let mut session = client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    assert!(matches!(
        store
            .stage_revive_batch(&mut session, &sandbox, &ctx, &dispatch)
            .await,
        Ok(TransitionOutcome::Applied)
    ));
    assert!(matches!(
        commit_transaction(&mut session).await,
        CommitOutcome::Committed
    ));
    assert_eq!(
        store.read_revive_receiver_dispatch(&ctx).await.unwrap(),
        None
    );

    let native = sandbox
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .receipt
        .as_ref()
        .unwrap()
        .native_authority
        .as_ref()
        .unwrap();
    let permit = RuntimeTransitionPermit {
        runtime: RuntimeHandle(source.runtime_id.clone()),
        generation: source.provision_generation.unwrap(),
        controller_uid: native.sandbox_uid.clone(),
        resource_version: "fixture-version".into(),
        operation_id: ctx
            .keys()
            .supervisor_operation_key("revive.resume")
            .to_string(),
        action: RuntimeTransitionAction::Resume,
    };
    assert!(matches!(
        store.retained_transition_permit(&ctx, &sandbox, Some(&permit)).await.unwrap(),
        Confirmed::Applied(Some(ref saved)) if saved == &permit
    ));
    assert_eq!(
        store.read_revive_receiver_dispatch(&ctx).await.unwrap(),
        Some(dispatch.clone())
    );
    (client, name, store, sandbox, ctx, dispatch, permit)
}

#[cfg(test)]
pub(super) async fn verify_revive_receiver_readback() {
    let (client, name, store, sandbox, ctx, dispatch, permit) = prepared_dispatch_fixture().await;
    for stale in [
        {
            let mut stale = ctx.clone();
            stale.lease.op_fence += 1;
            stale
        },
        {
            let mut stale = ctx.clone();
            stale.attempt += 1;
            stale
        },
        {
            let mut stale = ctx.clone();
            stale.owner_epoch += 1;
            stale
        },
        {
            let mut stale = ctx.clone();
            stale.lease.phase = OpExecPhase::FencingRollback;
            stale
        },
    ] {
        assert_eq!(
            store.read_revive_receiver_dispatch(&stale).await.unwrap(),
            None
        );
    }
    let filter = doc! {"_id": sandbox.id.as_str()};
    for (field, replacement, original) in [
        (
            "op_revive_dispatch.boot_id",
            "a".repeat(32),
            dispatch.boot_id,
        ),
        (
            "op_revive_dispatch.home_identity",
            "different-home".into(),
            dispatch.home_identity,
        ),
        (
            "op_runtime_transition_permit.operation_id",
            "foreign-operation".into(),
            permit.operation_id,
        ),
    ] {
        store
            .sandboxes
            .update_one(filter.clone(), doc! {"$set": {field: replacement}})
            .await
            .unwrap();
        assert_eq!(
            store.read_revive_receiver_dispatch(&ctx).await,
            Err(SandboxStoreError::Conflict)
        );
        store
            .sandboxes
            .update_one(filter.clone(), doc! {"$set": {field: original}})
            .await
            .unwrap();
    }
    store
        .sandboxes
        .update_one(filter, doc! {"$set": {"op_lease.lease_until_ms": 0_i64}})
        .await
        .unwrap();
    assert_eq!(
        store.read_revive_receiver_dispatch(&ctx).await.unwrap(),
        None
    );
    client.database(&name).drop().await.unwrap();
}

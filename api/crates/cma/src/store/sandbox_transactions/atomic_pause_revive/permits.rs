use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::sandbox_transactions::ApplyError;
use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, TransitionOutcome,
};
use cma_core_store::retained_provider_readback::permit_readback_rules::require_forward_controller;
use cma_core_store::retained_provider_readback::revive_readback_rules::{
    retained_target, RetainedTarget,
};
use cma_core_store::retained_provider_readback::rules::expected_forward_permit as forward_identity;
use cma_core_store::retained_provider_readback::transition_permit_rules::{
    dispatch_open, qualified_permit_route, stored_permit_use,
    PermitGeneration, PermitPurpose, PermitRuntime, StoredPermitUse,
};
use cma_core_store::retained_provider_readback::{
    check_pause_provider_source, check_provider_permit, provider_image_matches,
    read_forward_provider_permit, ExpectedProviderPermit,
};
use layer2_core::sandbox::lifecycle::{MajorOpKind, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use layer3_adapter::{RuntimeTransitionAction, RuntimeTransitionPermit};
use mongodb::bson::{self, doc};

use super::readback::retained_snapshot_matches;
use super::{
    corrupt, db_unavailable, executing_before_deadline, guarded_error,
};

impl MongoSandboxStore {
    /// Reconcile a committed Op 7 Resume before a replacement receiver is
    /// published, including after dispatch during executing recovery or rollback.
    pub(crate) async fn read_revive_resume_replay(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<RuntimeTransitionPermit>, SandboxStoreError> {
        let mut evidence = doc! {"op_runtime_transition_permit": {"$exists": true}};
        if dispatch_open(ctx.lease.phase) {
            evidence.insert("op_revive_rollback_suspend_permit", doc! {"$exists": false});
        }
        let Some((sandbox, row)) = self.read_revive_provider_source(ctx, evidence).await? else {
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
            layer3_adapter::RuntimeTransitionAction::Resume,
            "revive.resume",
        )
        .map(Some)
    }

    /// Recover the admitted Suspend after the original boot has stopped.
    // formal: blocked — Route the pinned runtime and validate its Home before reading the retained permit. | MongoDB driver and BSON decoding | retained_target, check_pause_provider_source and read_forward_provider_permit | store::sandbox_controls::atomic_pause_revive::command::tests::pause_suspend_replay_qualifies_the_persisted_permit
    pub(crate) async fn read_pause_suspend_replay(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<RuntimeTransitionPermit>, SandboxStoreError> {
        let Some(RetainedTarget::Pause(target)) = retained_target(
            MajorOpKind::PauseSandbox,
            &ctx.quiescence_target,
            ctx.runtime_generation,
        ) else {
            return Ok(None);
        };
        let Some((sandbox, row)) = self
            .read_retained_provider_row(
                ctx,
                MajorOpKind::PauseSandbox,
                SandboxStatus::Pausing,
                doc! {"op_runtime_transition_permit": {"$exists": true}},
            )
            .await?
        else {
            return Ok(None);
        };
        let source = check_pause_provider_source(&sandbox, &row, &target)?;
        read_forward_permit(
            ctx,
            &sandbox,
            source,
            &row,
            layer3_adapter::RuntimeTransitionAction::Suspend,
            "pause.suspend",
        )
        .map(Some)
    }

    /// Recover the original provider version or reserve the proposed version
    /// before the first runtime mutation. Only the committed version can be used.
    pub(crate) async fn retained_transition_permit(
        &self,
        ctx: &OperationContext,
        expected: &Sandbox,
        proposed: Option<&RuntimeTransitionPermit>,
    ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError> {
        self.retained_permit(ctx, expected, proposed, PermitPurpose::Forward)
            .await
    }

    /// Recheck current credit for the exact permit just before sending Resume.
    // formal: blocked — Require executing custody and the original Resume permit before reading the stored payer's credit on that snapshot. | MongoDB snapshot and credit storage | retained_read_guard, check_revive_provider_source and check_revive_resume_slot | store::sandbox_controls::atomic_pause_revive::command::tests::revive_checks_current_credit_before_resuming_with_the_stored_permit
    pub(crate) async fn check_retained_revive_start(
        &self,
        ctx: &OperationContext,
        expected: &Sandbox,
        outgoing: &RuntimeTransitionPermit,
    ) -> Result<(), SandboxStoreError> {
        use crate::store::transaction_terminal::{GuardedSession, GuardedTerminal as _};
        use crate::store::work_schema::sandbox_phase_filter;
        use cma_core_store::retained_provider_readback::revive_readback_rules::{
            retained_read_guard, RetainedReadGuard,
        };
        use cma_core_store::retained_provider_readback::{
            check_revive_provider_source, check_revive_resume_slot,
        };
        use layer2_core::sandbox::lifecycle::OpExecPhase;

        let Some(preflight) = self
            .fresh_runtime_credit(&expected.owner)
            .await
            .map_err(db_unavailable)?
        else {
            return Ok(());
        };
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
        let phase = sandbox_phase_filter(
            SandboxStatus::Reviving.as_str(),
            ctx,
            OpExecPhase::Executing,
            true,
        )?;
        let mut session = GuardedSession::new(
            self.client.start_session().await.map_err(db_unavailable)?,
            true,
        );
        cma_kit_mongo::session::start_snapshot_transaction(&mut session)
            .await
            .map_err(db_unavailable)?;
        let checked = async {
            let row = self
                .sandboxes
                .find_one(doc! {"$and": [phase, executing_before_deadline()]})
                .session(&mut *session)
                .await
                .map_err(db_unavailable)?
                .ok_or(SandboxStoreError::Conflict)?;
            let parent = super::readback::decode_retained_provider_row(&row, ctx)?
                .ok_or(SandboxStoreError::Conflict)?;
            if !retained_snapshot_matches(&row, expected).map_err(super::domain_error)? {
                return Err(SandboxStoreError::Conflict);
            }
            check_revive_provider_source(&parent, &row, &allocation)?;
            let source = parent
                .retained_runtime_binding()
                .ok_or(SandboxStoreError::Conflict)?;
            let key = ctx.keys().supervisor_operation_key("revive.resume");
            let permit = expected_forward_permit(
                &parent,
                source,
                key.as_str(),
                RuntimeTransitionAction::Resume,
            )?;
            check_revive_resume_slot(&row, &permit, outgoing)?;
            self.check_fresh_runtime_credit(&mut session, &parent, Some(&preflight))
                .await
                .map_err(db_unavailable)?
        }
        .await;
        let mut session = session.disarm();
        let ended = session.abort_guarded().await.map_err(db_unavailable);
        checked.and(ended)
    }

    pub(crate) async fn retained_revive_rollback_permit(
        &self,
        ctx: &OperationContext,
        expected: &Sandbox,
        proposed: Option<&RuntimeTransitionPermit>,
    ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError> {
        self.retained_permit(ctx, expected, proposed, PermitPurpose::ReviveRollback)
            .await
    }

    // formal: blocked — Qualify the request and route before reading or settling the exact retained permit. | MongoDB driver and permit BSON codec | qualified_permit_route, check_provider_permit and retained_readback_replay | store::sandbox_controls::atomic_pause_revive::command::tests::revive_resume_replay_qualifies_the_persisted_permit
    async fn retained_permit(
        &self,
        ctx: &OperationContext,
        expected: &Sandbox,
        proposed: Option<&RuntimeTransitionPermit>,
        purpose: PermitPurpose,
    ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError> {
        use crate::store::sandbox_mongo::start_transaction;
        use crate::store::work_schema::sandbox_phase_filter;

        let Some(route) = qualified_permit_route(
            &ctx.resource,
            ctx.sandbox_id.as_str(),
            expected.id.as_str(),
            purpose,
            proposed,
            ctx.lease.op_kind,
            ctx.lease.phase,
            (ctx.runtime_generation, expected.lifecycle.runtime_generation_high_water),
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
        let expected_permit = ExpectedProviderPermit {
            operation_id: key.as_str(),
            action: route.action,
            runtime_id: &source.runtime_id,
            generation: match route.generation {
                PermitGeneration::Source => source.provision_generation,
                PermitGeneration::Operation => Some(ctx.runtime_generation),
            },
            controller_uid: &controller.sandbox_uid,
        };
        let validate = |permit: &RuntimeTransitionPermit| -> Result<(), ApplyError> {
            check_provider_permit(permit, &expected_permit).map_err(ApplyError::Domain)
        };
        let mut session = self.client.start_session().await.map_err(db_unavailable)?;
        start_transaction(&mut session)
            .await
            .map_err(db_unavailable)?;
        let staged = async {
            let id = ctx.resource_id();
            match check_fence(&self.sandboxes, &mut session, id, ctx.lease.op_fence)
                .await
                .map_err(guarded_error)?
            {
                FenceCheck::Current => {}
                FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
                FenceCheck::Superseded => return Ok(Confirmed::Superseded),
            }
            let mut predicate = sandbox_phase_filter(status.as_str(), ctx, ctx.lease.phase, true)
                .map_err(ApplyError::Domain)?;
            if dispatch_open(ctx.lease.phase) {
                predicate.insert(
                    "$and",
                    [doc! {
                        "$expr": { "$lt": [{ "$toLong": "$$NOW" }, "$op_lease.deadline_at_ms"] }
                    }],
                );
            }
            let Some(row) = self
                .sandboxes
                .find_one(predicate.clone())
                .session(&mut session)
                .await
                .map_err(ApplyError::Driver)?
            else {
                return Ok(Confirmed::Superseded);
            };
            if !retained_snapshot_matches(&row, expected)? {
                return Ok(Confirmed::Superseded);
            }
            if !provider_image_matches(&row, &source.runtime_version) {
                return Err(corrupt(
                    "transition image disagrees with the retained runtime".into(),
                ));
            }
            let stored_value = row.get(field);
            let stored = stored_value
                .cloned()
                .map(bson::deserialize_from_bson::<RuntimeTransitionPermit>)
                .transpose()
                .map_err(|error| corrupt(error.to_string()))?;
            if let Some(permit) = &stored {
                validate(permit)?;
            }
            // Forward permits stay immutable. Only rollback of the same
            // successor can replace its recorded provider version.
            match stored_permit_use(purpose, stored.as_ref(), proposed, |current, next| {
                current == next
            }) {
                StoredPermitUse::Replay => return Ok(Confirmed::Replayed(stored)),
                StoredPermitUse::Reserve => {}
                StoredPermitUse::Replace => {
                    predicate.insert(field, stored_value.cloned());
                }
            }
            let Some(permit) = proposed else {
                return Ok(Confirmed::Replayed(None));
            };
            validate(permit)?;
            let encoded =
                bson::serialize_to_bson(permit).map_err(|error| corrupt(error.to_string()))?;
            match transition_with_fence_where(
                &self.sandboxes,
                &mut session,
                id,
                ctx.lease.op_fence,
                status.as_str(),
                predicate,
                doc! {"$set": {field: encoded}},
            )
            .await
            .map_err(guarded_error)?
            {
                TransitionOutcome::Applied => Ok(Confirmed::Applied(Some(permit.clone()))),
                TransitionOutcome::StaleFence => Ok(Confirmed::StaleFence),
                TransitionOutcome::Superseded => Ok(Confirmed::Superseded),
            }
        }
        .await;
        self.settle_retained_write(&mut session, staged, |permit| {
            let mut replay = sandbox_phase_filter(status.as_str(), ctx, ctx.lease.phase, true)?;
            if dispatch_open(ctx.lease.phase) {
                replay.insert("$and", [executing_before_deadline()]);
            }
            let encoded = bson::serialize_to_bson(permit)
                .map_err(|err| SandboxStoreError::Corrupt(err.to_string()))?;
            replay.insert(field, encoded.clone());
            let evidence = (ctx.lease.op_kind == MajorOpKind::ReviveSandbox)
                .then_some(super::settlement::PermitCommitEvidence {
                    field,
                    permit: encoded,
                });
            Ok((replay, evidence))
        })
        .await
    }
}

// formal: blocked — Decode the original permit and check its actual provider coordinates before returning it. | BSON and deterministic operation keys | provider_permit_matches checks the decoded provider coordinates | store::sandbox_controls::atomic_pause_revive::command::tests::revive_resume_replay_qualifies_the_persisted_permit
fn read_forward_permit(
    ctx: &OperationContext,
    sandbox: &Sandbox,
    source: &layer2_core::sandbox::RuntimeBinding,
    row: &mongodb::bson::Document,
    action: RuntimeTransitionAction,
    effect: &str,
) -> Result<RuntimeTransitionPermit, SandboxStoreError> {
    let key = ctx.keys().supervisor_operation_key(effect);
    let expected = expected_forward_permit(sandbox, source, key.as_str(), action)?;
    read_forward_provider_permit(row, &expected)
}

// formal: no decision — Project the original Home UID through cma_core_store::retained_provider_readback::permit_readback_rules::require_forward_controller and the original transition fields through cma_core_store::retained_provider_readback::rules::expected_forward_permit.
fn expected_forward_permit<'a>(
    sandbox: &'a Sandbox,
    source: &'a layer2_core::sandbox::RuntimeBinding,
    operation_id: &'a str,
    action: RuntimeTransitionAction,
) -> Result<ExpectedProviderPermit<'a>, SandboxStoreError> {
    let controller = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.receipt.as_ref())
        .and_then(|receipt| receipt.native_authority.as_ref())
        .map(|native| native.sandbox_uid.as_str());
    let controller = require_forward_controller(controller, SandboxStoreError::Conflict)?;
    Ok(forward_identity(
        operation_id,
        action,
        &source.runtime_id,
        source.provision_generation,
        controller,
    ))
}

#[cfg(test)]
mod permit_readback_tests {
    use super::*;

    #[test]
    fn expected_forward_permit_keeps_exact_native_controller_and_conflict() {
        let sandbox = MongoSandboxStore::retained_pause_fixture_sandbox();

        let source = sandbox.runtime.as_ref().unwrap().clone();
        let original = sandbox
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .receipt
            .as_ref()
            .unwrap()
            .native_authority
            .as_ref()
            .unwrap()
            .sandbox_uid
            .clone();

        let action = RuntimeTransitionAction::Resume;
        let expected =
            expected_forward_permit(&sandbox, &source, "resume-original", action).unwrap();
        assert_eq!(expected.controller_uid, original);
        assert_eq!(expected.operation_id, "resume-original");
        assert_eq!(expected.runtime_id, source.runtime_id);
        assert_eq!(expected.generation, source.provision_generation);
        assert!(matches!(
            expected.action,
            cma_core_store::retained_provider_readback::rules::PermitAction::Resume
        ));

        let mut without_authority = sandbox.clone();
        without_authority
            .lifecycle
            .home
            .as_mut()
            .unwrap()
            .receipt
            .as_mut()
            .unwrap()
            .native_authority = None;
        let mut without_receipt = sandbox.clone();
        without_receipt.lifecycle.home.as_mut().unwrap().receipt = None;
        let mut without_home = sandbox.clone();
        without_home.lifecycle.home = None;

        for absent in [&without_authority, &without_receipt, &without_home] {
            assert!(matches!(
                expected_forward_permit(absent, &source, "resume-original", action),
                Err(SandboxStoreError::Conflict)
            ));
        }
    }
}

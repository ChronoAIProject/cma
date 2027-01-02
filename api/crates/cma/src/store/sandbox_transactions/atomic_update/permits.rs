use super::{
    conflict, corrupt, guarded, read_target, ApplyError, ImageUpdateRollback, ImageUpdateTarget,
};
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::sandbox_mongo::{commit_transaction, start_transaction};
use crate::store::transaction_terminal::GuardedTerminal as _;
use crate::store::work_schema::sandbox_phase_filter;
use crate::store::MongoSandboxStore;
use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, TransitionOutcome,
};
use cma_core_store::retained_provider_readback::settlement_rules::{settled_commit, SettledCommit};
pub(crate) use cma_core_store::sandbox_transactions::image_update_permit::ImageUpdateEffect;
use cma_operation_runner::fenced_timeout::image_update_rules::{
    exact_permit, image_permit_stage, launch_source, permit_generation, permit_source,
    plan_permit_change, validate_image_permit, ImagePermitKind, ImagePermitStage, LaterEffects,
    LaunchSource, PermitAnchorGenerations, PermitAuthority, PermitChange, PermitEntry, PermitPin,
    PermitRevision, PermitValidation, RefreshGuard, TransitionPin,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer3_adapter::{RetainedStartupPolicyPredecessor, RuntimeTransitionPermit};
use mongodb::bson::{self, doc, Document};
use mongodb::ClientSession;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ImageUpdatePermit {
    pub(crate) transition: RuntimeTransitionPermit,
    pub(crate) predecessor: Option<RetainedStartupPolicyPredecessor>,
}

impl ImageUpdatePermit {
    // formal: no decision — Keep the raw value adjacent to its borrowed coordinates.
    fn entry(&self) -> PermitEntry<'_, Self> {
        PermitEntry {
            value: self,
            pin: self.pin(),
        }
    }

    // formal: no decision — Borrow the full recorded transition and predecessor.
    pub(crate) fn pin(&self) -> PermitPin<'_> {
        PermitPin {
            transition: transition_pin(&self.transition),
            predecessor: self.predecessor.as_ref().map(launch_predecessor),
        }
    }

    // formal: blocked — Compare the scoped replay with the confirmed launch permit. | Cross-crate projection | Borrow the complete transition and optional predecessor on both permits for cma_operation_runner::fenced_timeout::image_update_rules::exact_permit. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::b4_mongo_contracts::image_update_replays_exact_launch_before_or_after_provider_application
    pub(crate) fn matches_permit(&self, other: &Self) -> bool {
        exact_permit(self.pin(), other.pin())
    }

    // formal: no decision — Carry the stored effect tag to its corresponding Runner variant.
    pub(crate) fn kind(effect: ImageUpdateEffect) -> ImagePermitKind {
        match effect {
            ImageUpdateEffect::SuspendOriginal => ImagePermitKind::SuspendOriginal,
            ImageUpdateEffect::SuspendRollbackSource => ImagePermitKind::SuspendRollbackSource,
            ImageUpdateEffect::StartTarget => ImagePermitKind::StartTarget,
            ImageUpdateEffect::SuspendTarget => ImagePermitKind::SuspendTarget,
            ImageUpdateEffect::StartAnchor => ImagePermitKind::StartAnchor,
            ImageUpdateEffect::SuspendAnchor => ImagePermitKind::SuspendAnchor,
        }
    }
}

// formal: no decision — Borrow the existing transition coordinates.
pub(super) fn transition_pin(transition: &RuntimeTransitionPermit) -> TransitionPin<'_> {
    TransitionPin {
        operation: &transition.operation_id,
        runtime: &transition.runtime.0,
        generation: transition.generation,
        action: transition.action,
        uid: &transition.controller_uid,
        version: &transition.resource_version,
    }
}

// formal: no decision — Borrow all fields of the retained predecessor.
fn launch_predecessor(predecessor: &RetainedStartupPolicyPredecessor) -> LaunchSource<'_> {
    LaunchSource {
        uid: &predecessor.uid,
        version: &predecessor.resource_version,
        generation: predecessor.generation,
        home: &predecessor.home_identity,
        image: &predecessor.image,
        request: &predecessor.request_sha256,
        journal_recovery: predecessor.journal_recovery,
    }
}

impl MongoSandboxStore {
    /// Read a prior launch permit for physical fencing in R2. The caller
    /// can use this only to close dispatch, including after expiry.
    pub(crate) async fn image_update_launch_permit_for_rollback(
        &self,
        ctx: &OperationContext,
        effect: ImageUpdateEffect,
    ) -> Result<Confirmed<Option<ImageUpdatePermit>>, SandboxStoreError> {
        if !effect.route().rollback_read_allowed(ctx.lease.phase) {
            return Ok(Confirmed::Superseded);
        }
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        let result = self
            .image_update_permit_in(&mut session, ctx, effect, None, None, true)
            .await;
        session.abort_guarded().await.map_err(unavailable)?;
        result.map_err(|error| match error {
            ApplyError::Domain(error) => error,
            ApplyError::Driver(error) => unavailable(error),
        })
    }

    /// The adapter may inspect provider state between the read and the write.
    /// Dispatch uses only the permit confirmed by the second transaction.
    pub(crate) async fn image_update_permit(
        &self,
        ctx: &OperationContext,
        effect: ImageUpdateEffect,
        proposed: Option<&ImageUpdatePermit>,
    ) -> Result<Confirmed<Option<ImageUpdatePermit>>, SandboxStoreError> {
        self.write_image_update_permit(ctx, effect, proposed, None)
            .await
    }

    /// Replace the exact stored permit while the operation still owes the
    /// suspend. The caller observes the provider after reading the prior permit.
    pub(crate) async fn refresh_image_update_suspend_permit(
        &self,
        ctx: &OperationContext,
        effect: ImageUpdateEffect,
        prior: &ImageUpdatePermit,
        proposed: &ImageUpdatePermit,
    ) -> Result<Confirmed<Option<ImageUpdatePermit>>, SandboxStoreError> {
        self.write_image_update_permit(ctx, effect, Some(proposed), Some(prior))
            .await
    }

    // formal: blocked — Commit only the selected permit and keep the exact replay or error after abort. | MongoDB transaction | Apply image_permit_stage to the transaction result and settled_commit to the reply, leaving uncertain writes for a subsequent read. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::b4_mongo_contracts::runtime_update_rollback_refreshes_target_suspend_after_takeover
    async fn write_image_update_permit(
        &self,
        ctx: &OperationContext,
        effect: ImageUpdateEffect,
        proposed: Option<&ImageUpdatePermit>,
        refreshing: Option<&ImageUpdatePermit>,
    ) -> Result<Confirmed<Option<ImageUpdatePermit>>, SandboxStoreError> {
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        let result = self
            .image_update_permit_in(&mut session, ctx, effect, proposed, refreshing, false)
            .await;
        match image_permit_stage(result) {
            ImagePermitStage::Commit(permit) => {
                match settled_commit(commit_transaction(&mut session).await) {
                    SettledCommit::Applied => Ok(Confirmed::Applied(Some(permit))),
                    SettledCommit::ReadBack(error) | SettledCommit::Unavailable(error) => {
                        // A subsequent read can confirm the persisted permit. The
                        // uncertain writer has no authority to dispatch it.
                        Err(unavailable(error))
                    }
                }
            }
            ImagePermitStage::Abort(other) => {
                session.abort_guarded().await.map_err(unavailable)?;
                other.map_err(|error| match error {
                    ApplyError::Domain(error) => error,
                    ApplyError::Driver(error) => unavailable(error),
                })
            }
        }
    }

    async fn image_update_permit_in(
        &self,
        session: &mut ClientSession,
        ctx: &OperationContext,
        effect: ImageUpdateEffect,
        proposed: Option<&ImageUpdatePermit>,
        refreshing: Option<&ImageUpdatePermit>,
        for_rollback: bool,
    ) -> Result<Confirmed<Option<ImageUpdatePermit>>, ApplyError> {
        let route = effect.route();
        if !route.row_access_allowed(ctx.lease.op_kind, ctx.lease.phase, for_rollback) {
            return Ok(Confirmed::Superseded);
        }
        let id = ctx.resource_id();
        match check_fence(&self.sandboxes, session, id, ctx.lease.op_fence)
            .await
            .map_err(guarded)?
        {
            FenceCheck::Current => (),
            FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
            FenceCheck::Superseded => return Ok(Confirmed::Superseded),
        }
        let predicate = sandbox_phase_filter("rotating", ctx, ctx.lease.phase, true)
            .map_err(ApplyError::Domain)?;
        let Some(row) = self
            .sandboxes
            .find_one(predicate.clone())
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
        else {
            return Ok(Confirmed::Superseded);
        };
        let target = read_target(&row, ctx).map_err(ApplyError::Domain)?;
        let sandbox = super::read_sandbox(&row).map_err(ApplyError::Domain)?;
        let rollback = read_rollback(&row, &target, &sandbox)?;
        let mut predicate = predicate;
        if let Some(deadline) = route.enforced_deadline(
            ctx.lease.deadline_at_ms,
            rollback.as_ref().map(|leg| leg.deadline_at_ms),
            for_rollback,
        ) {
            let within_deadline = doc! {"$expr": {"$lt": [{"$toLong": "$$NOW"}, deadline]}};
            predicate = doc! {"$and": [predicate, within_deadline]};
            if self
                .sandboxes
                .find_one(predicate.clone())
                .projection(doc! {"_id": 1})
                .session(&mut *session)
                .await
                .map_err(ApplyError::Driver)?
                .is_none()
            {
                return Ok(Confirmed::Superseded);
            }
        }
        let field = route.field;
        let stored = read_permit(&row, effect)?;
        validate_permit(
            ctx,
            &sandbox,
            &target,
            rollback.as_ref(),
            effect,
            stored.as_ref().or(proposed),
        )?;
        let recovery = sandbox
            .lifecycle
            .unpublished_recovery
            .as_ref()
            .map(|state| (state.proof.boot_id.is_some(), state.quiescence.is_some()));
        // Read-only validation supplies the candidate error. A stale prior
        // or a later effect still wins before the candidate can be used.
        let validation = if refreshing.is_some() {
            validate_permit(ctx, &sandbox, &target, rollback.as_ref(), effect, proposed)
        } else {
            Ok(())
        };
        let change = plan_permit_change(
            PermitRevision {
                stored: stored.as_ref().map(ImageUpdatePermit::entry),
                prior: refreshing.map(ImageUpdatePermit::entry),
                proposed: proposed.map(ImageUpdatePermit::entry),
            },
            ImageUpdatePermit::kind(effect),
            sandbox.runtime.is_some(),
            recovery,
            LaterEffects {
                target_launch: row.contains_key(ImageUpdateEffect::StartTarget.field()),
                rollback: row.contains_key("op_image_update_rollback"),
                anchor_launch: row.contains_key(ImageUpdateEffect::StartAnchor.field()),
            },
            validation,
        )?;
        let mut condition = Document::new();
        let permit = match change {
            PermitChange::Replay(observed) => return Ok(Confirmed::Replayed(observed.cloned())),
            PermitChange::Superseded => return Ok(Confirmed::Superseded),
            PermitChange::MissingProposal => return Err(conflict()),
            PermitChange::Insert(permit) => {
                condition.insert(field, doc! {"$exists": false});
                permit
            }
            PermitChange::Replace { permit, guard, .. } => {
                let later_fields = match guard {
                    RefreshGuard::BeforeRollback => [
                        "op_image_update_rollback",
                        ImageUpdateEffect::StartAnchor.field(),
                    ],
                    RefreshGuard::BeforeLaunch => [
                        ImageUpdateEffect::StartTarget.field(),
                        ImageUpdateEffect::StartAnchor.field(),
                    ],
                };
                condition.insert("$expr", doc! {"$eq": [
                    format!("${field}"),
                    {"$literal": row.get_document(field).map_err(|error| corrupt(error.to_string()))?},
                ]});
                for field in later_fields {
                    condition.insert(field, doc! {"$exists": false});
                }
                permit
            }
        };
        let mut update = Document::new();
        update.insert(
            field,
            bson::serialize_to_document(permit).map_err(|error| corrupt(error.to_string()))?,
        );
        let outcome = transition_with_fence_where(
            &self.sandboxes,
            session,
            id,
            ctx.lease.op_fence,
            "rotating",
            doc! { "$and": [predicate, condition] },
            doc! { "$set": update },
        )
        .await
        .map_err(guarded)?;
        Ok(match outcome {
            TransitionOutcome::Applied => Confirmed::Applied(Some(permit.clone())),
            TransitionOutcome::StaleFence => Confirmed::StaleFence,
            TransitionOutcome::Superseded => Confirmed::Superseded,
        })
    }
}

pub(super) fn read_permit(
    row: &Document,
    effect: ImageUpdateEffect,
) -> Result<Option<ImageUpdatePermit>, ApplyError> {
    row.get(effect.field())
        .map(|value| {
            bson::deserialize_from_bson(value.clone()).map_err(|error| corrupt(error.to_string()))
        })
        .transpose()
}

// formal: blocked — Validate the admitted provider coordinates for a stored or proposed permit. | Home identity decoding and cross-crate projections | Apply cma_operation_runner::fenced_timeout::image_update_rules::permit_generation to the actual effect and both generations, then validate_image_permit to the operation key, controller UID, provider fields and Home identity. | store::sandbox_transactions::atomic_update::late_target_tests::receiver_dispatch::image_update_requires_the_admitted_home_and_generation_even_on_empty_reads
pub(super) fn validate_permit(
    ctx: &OperationContext,
    sandbox: &layer2_core::sandbox::Sandbox,
    target: &ImageUpdateTarget,
    rollback: Option<&ImageUpdateRollback>,
    effect: ImageUpdateEffect,
    permit: Option<&ImageUpdatePermit>,
) -> Result<(), ApplyError> {
    let generation = permit_generation(
        permit_source(ImageUpdatePermit::kind(effect)),
        target.original_provider_generation(sandbox),
        target.generation,
        rollback.map(|leg| PermitAnchorGenerations {
            suspended_generation: leg.target_finality.suspended_generation,
            generation: leg.generation,
        }),
        conflict(),
    );
    let uid = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.receipt.as_ref())
        .and_then(|receipt| receipt.native_authority.as_ref())
        .map(|authority| authority.sandbox_uid.as_str());
    let key = ctx.keys().supervisor_operation_key(effect.key());
    let plan = validate_image_permit(
        PermitAuthority {
            operation: key.as_str(),
            runtime: &target.original.runtime_id,
            action: effect.action(),
            uid,
        },
        generation,
        permit.map(ImageUpdatePermit::pin),
        conflict(),
    )?;
    let PermitValidation::ReadHome { transition, source } = plan else {
        return Ok(());
    };
    let identity = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .ok_or_else(conflict)?
        .identity()
        .map_err(|error| corrupt(error.to_string()))?;
    launch_source(
        transition,
        source,
        &identity,
        target.generation,
        &target.original.runtime_version,
        &target.target_image,
    )
    .then_some(())
    .ok_or_else(conflict)
}

pub(super) fn reset_permits() -> Document {
    use ImageUpdateEffect::*;
    [
        SuspendOriginal,
        SuspendRollbackSource,
        StartTarget,
        SuspendTarget,
        StartAnchor,
        SuspendAnchor,
    ]
    .into_iter()
    .map(|effect| (effect.field().to_owned(), bson::Bson::String(String::new())))
    .collect()
}

pub(super) fn read_rollback(
    row: &Document,
    target: &ImageUpdateTarget,
    sandbox: &layer2_core::sandbox::Sandbox,
) -> Result<Option<ImageUpdateRollback>, ApplyError> {
    row.get("op_image_update_rollback")
        .map(|value| {
            let leg = bson::deserialize_from_bson::<ImageUpdateRollback>(value.clone())
                .map_err(|error| corrupt(error.to_string()))?;
            if !cma_operation_runner::fenced_timeout::image_update_rules::stored_anchor(
                target.generation,
                leg.generation,
                leg.deadline_at_ms,
            ) || !leg
                .target_finality
                .matches(target, target.original_provider_generation(sandbox)?)
                || !closed_target_launch_matches(row, &leg.target_finality.closed_launch)?
            {
                return Err(corrupt("invalid image rollback reservation".into()));
            }
            Ok(leg)
        })
        .transpose()
}

// formal: blocked — Match the closed launch against the actual stored StartTarget transition. | BSON decoding and cross-crate projection | Pass the retained and observed transition coordinates to cma_operation_runner::fenced_timeout::image_update_rules::closed_target. | store::sandbox_transactions::atomic_update::late_target_tests::receiver_dispatch::stopped_target_rollback_requires_a_closed_target_launch
pub(super) fn closed_target_launch_matches(
    row: &Document,
    closed_launch: &Option<RuntimeTransitionPermit>,
) -> Result<bool, ApplyError> {
    let recorded = row
        .get(ImageUpdateEffect::StartTarget.field())
        .map(|value| {
            bson::deserialize_from_bson::<ImageUpdatePermit>(value.clone())
                .map(|permit| permit.transition)
                .map_err(|error| corrupt(error.to_string()))
        })
        .transpose()?;
    Ok(
        cma_operation_runner::fenced_timeout::image_update_rules::closed_target(
            closed_launch.as_ref().map(transition_pin),
            recorded.as_ref().map(transition_pin),
        ),
    )
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

#[cfg(test)]
mod permit_tests {
    use super::{
        validate_permit, ApplyError, ImageUpdateEffect, ImageUpdatePermit, ImageUpdateTarget,
        SandboxStoreError,
    };
    use crate::sandbox::worker::fenced_timeout::{
        OperationContext, OperationResource, QuiescenceTarget,
    };
    use crate::store::sandbox_mongo_integration_tests::{
        native_home_fixture::native_home, sandbox,
    };
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::sandbox::{RuntimeBinding, Sandbox};
    use layer3_adapter::{
        RetainedStartupPolicyPredecessor, RuntimeHandle, RuntimeTransitionAction,
        RuntimeTransitionPermit,
    };

    fn saved() -> Sandbox {
        let mut value = sandbox("sbx-permit");
        value.lifecycle.home = Some(Box::new(native_home(&value.id)));
        value
    }

    fn context(value: &Sandbox) -> OperationContext {
        OperationContext {
            sandbox_id: value.id.clone(),
            resource: OperationResource::Sandbox,
            lease: ActiveOpLease::successor(
                None,
                "op_permit".into(),
                MajorOpKind::UpdateSandboxImage,
                "member-a".into(),
                1_700_000_000_000,
            )
            .expect("image update admission accepts a nonempty operation"),
            owner_epoch: 1,
            runtime_generation: 7,
            attempt: 0,
            quiescence_target: QuiescenceTarget::Allocation {
                allocation_id: "allocation-permit".into(),
                claim: None,
                controller: None,
            },
        }
    }

    fn target() -> ImageUpdateTarget {
        ImageUpdateTarget {
            request_id: "req-permit".into(),
            operation_id: "op_permit".into(),
            origin_fence: 1,
            target_image: "image-target".into(),
            original: RuntimeBinding {
                boot_id: None,
                runtime_id: "runtime-a".into(),
                runtime_version: "image-original".into(),
                provision_generation: Some(4),
                bound_at: "2026-09-05T00:00:00Z".into(),
            },
            generation: 7,
        }
    }

    fn operation_id(ctx: &OperationContext, effect: ImageUpdateEffect) -> String {
        ctx.keys()
            .supervisor_operation_key(effect.key())
            .to_string()
    }

    fn permit(
        ctx: &OperationContext,
        effect: ImageUpdateEffect,
        generation: u64,
        action: RuntimeTransitionAction,
        predecessor: Option<RetainedStartupPolicyPredecessor>,
    ) -> ImageUpdatePermit {
        ImageUpdatePermit {
            transition: RuntimeTransitionPermit {
                runtime: RuntimeHandle::new("runtime-a"),
                generation,
                controller_uid: "sandbox-uid".into(),
                resource_version: "rv-1".into(),
                operation_id: operation_id(ctx, effect),
                action,
            },
            predecessor,
        }
    }

    fn predecessor(
        identity: &str,
        image: &str,
        generation: u64,
    ) -> RetainedStartupPolicyPredecessor {
        RetainedStartupPolicyPredecessor {
            uid: "sandbox-uid".into(),
            resource_version: "rv-1".into(),
            request_sha256: "a".repeat(64),
            home_identity: identity.into(),
            image: image.into(),
            generation,
            journal_recovery: false,
        }
    }

    fn conflict(result: Result<(), ApplyError>) -> bool {
        matches!(result, Err(ApplyError::Domain(SandboxStoreError::Conflict)))
    }

    #[test]
    fn validate_permit_accepts_only_the_admitted_home_generation_and_permit() {
        let current = saved();
        let ctx = context(&current);
        let admitted = target();
        let identity = current
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .attachment()
            .unwrap()
            .identity()
            .expect("bound native home has an identity");

        let check = |sandbox: &Sandbox, effect, permit: Option<&ImageUpdatePermit>| {
            validate_permit(&ctx, sandbox, &admitted, None, effect, permit)
        };
        assert!(check(&current, ImageUpdateEffect::SuspendTarget, None).is_ok());

        let mut missing_uid = current.clone();
        missing_uid
            .lifecycle
            .home
            .as_mut()
            .unwrap()
            .receipt
            .as_mut()
            .unwrap()
            .native_authority = None;
        assert!(conflict(check(
            &missing_uid,
            ImageUpdateEffect::SuspendTarget,
            None
        )));

        let suspend = permit(
            &ctx,
            ImageUpdateEffect::SuspendTarget,
            7,
            RuntimeTransitionAction::Suspend,
            None,
        );
        assert!(check(&current, ImageUpdateEffect::SuspendTarget, Some(&suspend)).is_ok());

        let mut original_generation = suspend.clone();
        original_generation.transition.generation = 4;
        assert!(conflict(check(
            &current,
            ImageUpdateEffect::SuspendTarget,
            Some(&original_generation)
        )));

        let mut raw_key = suspend.clone();
        raw_key.transition.operation_id = ImageUpdateEffect::SuspendTarget.key().into();
        assert!(conflict(check(
            &current,
            ImageUpdateEffect::SuspendTarget,
            Some(&raw_key)
        )));

        let mut other_runtime = suspend.clone();
        other_runtime.transition.runtime = RuntimeHandle::new("runtime-b");
        assert!(conflict(check(
            &current,
            ImageUpdateEffect::SuspendTarget,
            Some(&other_runtime)
        )));

        let mut other_uid = suspend.clone();
        other_uid.transition.controller_uid = "other-uid".into();
        assert!(conflict(check(
            &current,
            ImageUpdateEffect::SuspendTarget,
            Some(&other_uid)
        )));

        let mut blank_version = suspend.clone();
        blank_version.transition.resource_version.clear();
        assert!(conflict(check(
            &current,
            ImageUpdateEffect::SuspendTarget,
            Some(&blank_version)
        )));

        assert!(conflict(check(
            &current,
            ImageUpdateEffect::StartAnchor,
            None
        )));

        let start = permit(
            &ctx,
            ImageUpdateEffect::StartTarget,
            4,
            RuntimeTransitionAction::Resume,
            Some(predecessor(&identity, "image-original", 4)),
        );
        assert!(check(&current, ImageUpdateEffect::StartTarget, Some(&start)).is_ok());

        let mut target_generation = start.clone();
        target_generation.transition.generation = 7;
        let launched = target_generation.predecessor.as_mut().unwrap();
        launched.generation = 7;
        launched.image = "image-target".into();
        assert!(conflict(check(
            &current,
            ImageUpdateEffect::StartTarget,
            Some(&target_generation)
        )));

        let mut target_image = start.clone();
        target_image.predecessor.as_mut().unwrap().image = "image-target".into();
        assert!(conflict(check(
            &current,
            ImageUpdateEffect::StartTarget,
            Some(&target_image)
        )));

        let mut other_home = start.clone();
        other_home.predecessor.as_mut().unwrap().home_identity = format!("{identity}-other");
        assert!(conflict(check(
            &current,
            ImageUpdateEffect::StartTarget,
            Some(&other_home)
        )));
    }
}

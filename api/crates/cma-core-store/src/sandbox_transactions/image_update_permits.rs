//! Reserve, refresh and read the provider permits of one image update.

use super::image_update_permit::ImageUpdateEffect;
use super::image_update_permit_rules::{
    later_step_begun, permit_generation, permit_predecessor_matches, permit_step, permit_usable,
    refresh_later_fields, refresh_step, rollback_leg_admitted, same_launch, same_target_end,
    source_generation, target_admitted, target_finality_admitted, AdmittedTarget,
    ExpectedPredecessor, OpenRecovery, PermitStep, PolicyPredecessor, RecoveryQuiet, RefreshStep,
    RollbackGenerations, RollbackLeg, TargetFinality, UpdateOperation,
};
use super::operation_phase_rules::{confirmed_transition, fence_refusal, marker_receipt};
use super::phase_write::{observe_commit, observe_write, store_error, unavailable};
use super::phase_write_rules::{phase_next, PhaseNext};
use super::{conflict, corrupt, ApplyError};
use crate::guarded::{check_fence, transition_with_fence_where};
use crate::retained_provider_readback::rules::{ExpectedProviderPermit, ProviderPermit};
use crate::retained_provider_readback::{check_provider_permit, permit_action};
use crate::transaction_terminal::publication::{
    commit_transaction, start_transaction, CommitOutcome,
};
use crate::transaction_terminal::GuardedTerminal as _;
use crate::work_schema::numbered_phase::operation_phase_filter;
use crate::CoreStore;
use cma_operation_runner::fenced_timeout::{Confirmed, OperationContext};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{RuntimeBinding, Sandbox};
use layer3_adapter::{RetainedStartupPolicyPredecessor, RuntimeTransitionPermit};
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::ClientSession;
use serde::{Deserialize, Serialize};

const ROLLBACK: &str = "op_image_update_rollback";

/// Decode the complete Sandbox of one row.
pub type SandboxDecoder = fn(&Document) -> Result<Sandbox, SandboxStoreError>;

/// The two functions of the store that an image update reads its row with.
#[derive(Clone, Copy)]
pub struct ImageUpdateReads {
    pub decode_sandbox: SandboxDecoder,
    /// Accept an image only by its immutable digest.
    pub immutable_image: fn(&str) -> bool,
}

/// The admitted target of one image update and the runtime that it replaces.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ImageUpdateTarget {
    pub request_id: String,
    pub operation_id: String,
    pub origin_fence: u64,
    pub target_image: String,
    pub original: RuntimeBinding,
    pub generation: u64,
}

/// The reserved return to the original image.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ImageUpdateRollback {
    pub target_finality: ImageUpdateTargetFinality,
    pub generation: u64,
    pub deadline_at_ms: i64,
}

/// The recorded end of the target runtime.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ImageUpdateTargetFinality {
    pub operation_id: String,
    pub origin_fence: u64,
    pub runtime_id: String,
    pub target_generation: u64,
    pub suspended_generation: u64,
    pub closed_launch: Option<RuntimeTransitionPermit>,
}

/// One provider write of an image update, stored before its dispatch.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ImageUpdatePermit {
    pub transition: RuntimeTransitionPermit,
    pub predecessor: Option<RetainedStartupPolicyPredecessor>,
}

/// One request for the permit of an effect.
#[derive(Clone, Copy)]
pub struct PermitRequest<'a> {
    pub effect: ImageUpdateEffect,
    pub proposed: Option<&'a ImageUpdatePermit>,
    pub refreshing: Option<&'a ImageUpdatePermit>,
    pub for_rollback: bool,
}

impl ImageUpdateTarget {
    // formal: no decision — Borrow the fields that the permit rules compare.
    fn admitted(&self) -> AdmittedTarget<'_> {
        AdmittedTarget {
            operation_id: &self.operation_id,
            origin_fence: self.origin_fence,
            generation: self.generation,
            target_image: &self.target_image,
            original_image: &self.original.runtime_version,
            original_runtime: &self.original.runtime_id,
        }
    }

    // formal: core — Take the generation of the provider from a valid recovery or from the original runtime. | Sandbox aggregate | The recovery validates itself against its Sandbox. | sandbox_transactions::image_update_permit_rules::source_generation
    pub fn original_provider_generation(&self, sandbox: &Sandbox) -> Result<u64, ApplyError> {
        let recovery = sandbox.lifecycle.unpublished_recovery.as_deref();
        source_generation(
            recovery.map(|state| OpenRecovery {
                operation_id: &state.operation_id,
                source_generation: state.provider_source_generation(),
            }),
            &self.operation_id,
            self.original.provision_generation,
            || recovery.is_some_and(|state| state.validate_for(sandbox).is_ok()),
            || sandbox.lifecycle.suspended_runtime.as_deref() == Some(&self.original),
        )
        .ok_or_else(conflict)
    }
}

impl ImageUpdateTargetFinality {
    // formal: core — Compare the recorded end with the target and with the launch permit of the row. | BSON decoder | The launch permit is decoded only when everything else agrees. | sandbox_transactions::image_update_permit_rules::target_finality_admitted
    pub fn ends(
        &self,
        row: &Document,
        target: &ImageUpdateTarget,
        source_generation: u64,
    ) -> Result<bool, ApplyError> {
        target_finality_admitted(
            &self.recorded(),
            &target.admitted(),
            source_generation,
            || recorded_launch(row),
            same_launch_permit,
        )
    }

    // formal: core — Compare two recorded ends field by field. | Runtime permit representation | same_launch_permit compares the closed launch. | sandbox_transactions::image_update_permit_rules::same_target_end
    pub fn is_same(&self, other: &Self) -> bool {
        same_target_end(&self.recorded(), &other.recorded(), same_launch_permit)
    }

    // formal: no decision — Borrow the recorded end unchanged.
    fn recorded(&self) -> TargetFinality<'_, RuntimeTransitionPermit> {
        TargetFinality {
            operation_id: &self.operation_id,
            origin_fence: self.origin_fence,
            runtime_id: &self.runtime_id,
            target_generation: self.target_generation,
            suspended_generation: self.suspended_generation,
            closed_launch: self.closed_launch.as_ref(),
        }
    }
}

// formal: core — Compare two launch permits in all their fields. | Runtime permit representation | Every stored field is an operand. | sandbox_transactions::image_update_permit_rules::same_launch
fn same_launch_permit(
    recorded: &RuntimeTransitionPermit,
    closed: &RuntimeTransitionPermit,
) -> bool {
    same_launch(
        &ProviderPermit {
            operation_id: &recorded.operation_id,
            action: permit_action(recorded.action),
            runtime_id: &recorded.runtime.0,
            generation: recorded.generation,
            controller_uid: &recorded.controller_uid,
            resource_version: &recorded.resource_version,
        },
        &ProviderPermit {
            operation_id: &closed.operation_id,
            action: permit_action(closed.action),
            runtime_id: &closed.runtime.0,
            generation: closed.generation,
            controller_uid: &closed.controller_uid,
            resource_version: &closed.resource_version,
        },
    )
}

impl CoreStore {
    /// Read a prior launch permit for physical fencing in R2. The caller
    /// can use this only to close dispatch, including after expiry.
    // formal: blocked — Read the permit in a transaction that is always aborted. | MongoDB driver | Decided by sandbox_transactions::image_update_permit::PermitRoute::rollback_read_allowed. | image_update_permits::only_a_rollback_reads_an_expired_launch
    pub async fn image_update_launch_permit_for_rollback(
        &self,
        reads: ImageUpdateReads,
        ctx: &OperationContext,
        effect: ImageUpdateEffect,
    ) -> Result<Confirmed<Option<ImageUpdatePermit>>, SandboxStoreError> {
        if !effect.route().rollback_read_allowed(ctx.lease.phase) {
            return Ok(Confirmed::Superseded);
        }
        let mut session = self.permit_session().await?;
        let request = PermitRequest {
            effect,
            proposed: None,
            refreshing: None,
            for_rollback: true,
        };
        let result = self
            .image_update_permit_in(reads, &mut session, ctx, request)
            .await;
        session.abort_guarded().await.map_err(unavailable)?;
        result.map_err(store_error)
    }

    /// The adapter may inspect provider state between the read and the write.
    /// Dispatch uses only the permit confirmed by the second transaction.
    // formal: blocked — Read the permit of this effect or propose its first one. | MongoDB driver | No choice here. The shared write decides. | image_update_permits::an_unanswered_permit_is_unavailable
    pub async fn image_update_permit(
        &self,
        reads: ImageUpdateReads,
        ctx: &OperationContext,
        effect: ImageUpdateEffect,
        proposed: Option<&ImageUpdatePermit>,
    ) -> Result<Confirmed<Option<ImageUpdatePermit>>, SandboxStoreError> {
        let request = PermitRequest {
            effect,
            proposed,
            refreshing: None,
            for_rollback: false,
        };
        self.write_image_update_permit(reads, ctx, request).await
    }

    /// Replace the exact stored permit while the operation still owes the
    /// suspend. The caller observes the provider after reading the prior permit.
    // formal: blocked — Propose another permit in the place of the exact prior one. | MongoDB driver | No choice here. The shared write decides. | image_update_permits::an_unanswered_permit_is_unavailable
    pub async fn refresh_image_update_suspend_permit(
        &self,
        reads: ImageUpdateReads,
        ctx: &OperationContext,
        effect: ImageUpdateEffect,
        prior: &ImageUpdatePermit,
        proposed: &ImageUpdatePermit,
    ) -> Result<Confirmed<Option<ImageUpdatePermit>>, SandboxStoreError> {
        let request = PermitRequest {
            effect,
            proposed: Some(proposed),
            refreshing: Some(prior),
            for_rollback: false,
        };
        self.write_image_update_permit(reads, ctx, request).await
    }

    // formal: blocked — Open one transaction for a permit. | MongoDB driver | No choice here. | image_update_permits::an_unanswered_permit_is_unavailable
    async fn permit_session(&self) -> Result<ClientSession, SandboxStoreError> {
        let client = self.database().client();
        let mut session = client.start_session().await.map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        Ok(session)
    }

    // formal: blocked — Store one permit in its own transaction. | MongoDB driver | No choice here. finish_image_update_write decides the commit. | image_update_permits::an_unanswered_permit_is_unavailable
    async fn write_image_update_permit(
        &self,
        reads: ImageUpdateReads,
        ctx: &OperationContext,
        request: PermitRequest<'_>,
    ) -> Result<Confirmed<Option<ImageUpdatePermit>>, SandboxStoreError> {
        let mut session = self.permit_session().await?;
        let written = self
            .image_update_permit_in(reads, &mut session, ctx, request)
            .await;
        finish_image_update_write(&mut session, written).await
    }

    // formal: blocked — Judge the exact held row inside the open transaction, then store at most one permit. | MongoDB driver and BSON | Decided by sandbox_transactions::image_update_permit::PermitRoute::row_access_allowed, sandbox_transactions::operation_phase_rules::fence_refusal, sandbox_transactions::image_update_permit::PermitRoute::enforced_deadline, sandbox_transactions::image_update_permit_rules::permit_step, sandbox_transactions::image_update_permit_rules::refresh_later_fields and sandbox_transactions::image_update_permit_rules::refresh_step. | image_update_permits::another_operation_or_phase_reads_no_row
    pub async fn image_update_permit_in(
        &self,
        reads: ImageUpdateReads,
        session: &mut ClientSession,
        ctx: &OperationContext,
        request: PermitRequest<'_>,
    ) -> Result<Confirmed<Option<ImageUpdatePermit>>, ApplyError> {
        let effect = request.effect;
        let route = effect.route();
        if !route.row_access_allowed(ctx.lease.op_kind, ctx.lease.phase, request.for_rollback) {
            return Ok(Confirmed::Superseded);
        }
        let sandboxes = self.sandboxes();
        let id = ctx.resource_id();
        let fence = check_fence(&sandboxes, session, id, ctx.lease.op_fence).await?;
        if let Some(refused) = fence_refusal(fence) {
            return Ok(refused);
        }
        let mut held = operation_phase_filter("rotating", ctx, ctx.lease.phase, true)
            .map_err(ApplyError::Domain)?;
        let Some(row) = sandboxes
            .find_one(held.clone())
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
        else {
            return Ok(Confirmed::Superseded);
        };
        let target = read_target(reads.immutable_image, &row, ctx).map_err(ApplyError::Domain)?;
        let sandbox = (reads.decode_sandbox)(&row).map_err(ApplyError::Domain)?;
        let rollback = read_rollback(&row, &target, &sandbox)?;
        if let Some(deadline) = route.enforced_deadline(
            ctx.lease.deadline_at_ms,
            rollback.as_ref().map(|leg| leg.deadline_at_ms),
            request.for_rollback,
        ) {
            held = before_deadline(held, deadline);
            let open = sandboxes
                .find_one(held.clone())
                .projection(doc! {"_id": 1})
                .session(&mut *session)
                .await
                .map_err(ApplyError::Driver)?;
            if open.is_none() {
                return Ok(Confirmed::Superseded);
            }
        }
        let stored = read_permit(&row, effect)?;
        let judge = |permit: Option<&ImageUpdatePermit>| {
            validate_permit(ctx, &sandbox, &target, rollback.as_ref(), effect, permit)
        };
        judge(stored.as_ref().or(request.proposed))?;
        let step = permit_step(
            stored.as_ref(),
            request.refreshing,
            request.proposed,
            |left, right| left == right,
        );
        let (permit, condition) = match step {
            PermitStep::Replay => return Ok(Confirmed::Replayed(stored)),
            PermitStep::Supersede => return Ok(Confirmed::Superseded),
            PermitStep::Absent => return Ok(Confirmed::Replayed(None)),
            PermitStep::Unproposed => return Err(conflict()),
            PermitStep::Reserve(permit) => (permit, doc! {route.field: {"$exists": false}}),
            PermitStep::Refresh(permit) => {
                let recovery = sandbox.lifecycle.unpublished_recovery.as_deref();
                let later = refresh_later_fields(
                    effect,
                    sandbox.runtime.as_ref(),
                    recovery.map(|recovery| RecoveryQuiet {
                        boot: recovery.proof.boot_id.as_ref(),
                        quiescence: recovery.quiescence.as_ref(),
                    }),
                );
                let Some(later) = later else {
                    return Ok(Confirmed::Superseded);
                };
                let refresh = refresh_step(
                    || later_step_begun(later.map(|field| row.get(field))),
                    || judge(Some(permit)),
                    || stored.as_ref() == Some(permit),
                )?;
                match refresh {
                    RefreshStep::Supersede => return Ok(Confirmed::Superseded),
                    RefreshStep::Replay => return Ok(Confirmed::Replayed(stored)),
                    RefreshStep::Replace => (permit, unchanged_permit(&row, route.field, later)?),
                }
            }
        };
        let mut update = Document::new();
        update.insert(
            route.field,
            bson::serialize_to_document(permit).map_err(corrupt)?,
        );
        let outcome = transition_with_fence_where(
            &sandboxes,
            session,
            id,
            ctx.lease.op_fence,
            "rotating",
            doc! {"$and": [held, condition]},
            doc! {"$set": update},
        )
        .await?;
        Ok(marker_receipt(
            confirmed_transition(outcome),
            Some(permit.clone()),
        ))
    }
}

/// Commit an applied write and end every other attempt.
// formal: blocked — Commit only an applied write and return it only after a confirmed commit. | MongoDB driver | Decided by sandbox_transactions::phase_write_rules::phase_next and sandbox_transactions::image_update_permit_rules::permit_usable. | image_update_permits::an_unanswered_permit_is_unavailable
pub(super) async fn finish_image_update_write<T>(
    session: &mut ClientSession,
    written: Result<Confirmed<T>, ApplyError>,
) -> Result<Confirmed<T>, SandboxStoreError> {
    if phase_next(observe_write(&written)) != PhaseNext::Commit {
        session.abort_guarded().await.map_err(unavailable)?;
        return written.map_err(store_error);
    }
    let committed = commit_transaction(session).await;
    // A subsequent read can confirm the persisted write. The uncertain
    // writer has no authority to dispatch it.
    if permit_usable(observe_commit(&committed)) {
        return written.map_err(store_error);
    }
    Err(match committed {
        CommitOutcome::Retry(error)
        | CommitOutcome::Unknown(error)
        | CommitOutcome::Failed(error) => unavailable(error),
        CommitOutcome::Committed => unavailable("the write was not confirmed"),
    })
}

// formal: blocked — Add the server time limit to the held row. | BSON | Decided by sandbox_transactions::image_update_permit::PermitRoute::enforced_deadline. | image_update_permits::a_write_names_the_open_deadline
pub fn before_deadline(held: Document, deadline_at_ms: i64) -> Document {
    let open = doc! {"$expr": {"$lt": [{"$toLong": "$$NOW"}, deadline_at_ms]}};
    doc! {"$and": [held, open]}
}

// formal: blocked — Name the exact stored permit and the absence of both later steps. | BSON | Decided by sandbox_transactions::image_update_permit_rules::refresh_later_fields. | image_update_permits::a_refresh_names_the_stored_permit
pub fn unchanged_permit(
    row: &Document,
    field: &str,
    later: [&'static str; 2],
) -> Result<Document, ApplyError> {
    let stored = row.get_document(field).map_err(corrupt)?;
    let mut condition = doc! {"$expr": {"$eq": [format!("${field}"), {"$literal": stored}]}};
    for field in later {
        condition.insert(field, doc! {"$exists": false});
    }
    Ok(condition)
}

// formal: core — Read the target only for the operation that the row admitted. | BSON decoder and image digest | Every failure reads as the same corrupt target. | sandbox_transactions::image_update_permit_rules::target_admitted
pub fn read_target(
    immutable_image: fn(&str) -> bool,
    row: &Document,
    ctx: &OperationContext,
) -> Result<ImageUpdateTarget, SandboxStoreError> {
    let invalid = || SandboxStoreError::Corrupt("invalid admitted image update target".into());
    let target: ImageUpdateTarget = bson::deserialize_from_document(
        row.get_document("op_image_update_target")
            .map_err(|_| invalid())?
            .clone(),
    )
    .map_err(|_| invalid())?;
    let operation = UpdateOperation {
        operation_id: &ctx.lease.op_id,
        origin_fence: ctx.lease.originating_fence(),
        generation: ctx.runtime_generation,
    };
    let rollback_image = row.get_str("rollback_image").ok();
    if target_admitted(&target.admitted(), &operation, rollback_image, |image| {
        immutable_image(image)
    }) {
        Ok(target)
    } else {
        Err(invalid())
    }
}

// formal: core — Read the reserved return only when it follows the target of this row. | BSON decoder | ImageUpdateTargetFinality::ends judges the recorded end of the target. | sandbox_transactions::image_update_permit_rules::rollback_leg_admitted
pub fn read_rollback(
    row: &Document,
    target: &ImageUpdateTarget,
    sandbox: &Sandbox,
) -> Result<Option<ImageUpdateRollback>, ApplyError> {
    let Some(leg) = decoded::<ImageUpdateRollback>(row, ROLLBACK)? else {
        return Ok(None);
    };
    let admitted = rollback_leg_admitted(
        RollbackLeg {
            generation: leg.generation,
            deadline_at_ms: leg.deadline_at_ms,
        },
        target.generation,
        || {
            let source = target.original_provider_generation(sandbox)?;
            leg.target_finality.ends(row, target, source)
        },
    )?;
    if admitted {
        Ok(Some(leg))
    } else {
        Err(corrupt("invalid image rollback reservation"))
    }
}

// formal: blocked — Read the stored permit of one effect. | BSON decoder | No choice here. A missing field is no permit. | image_update_permits::a_malformed_record_is_corrupt
pub fn read_permit(
    row: &Document,
    effect: ImageUpdateEffect,
) -> Result<Option<ImageUpdatePermit>, ApplyError> {
    decoded(row, effect.field())
}

// formal: core — Judge the provider identity of a permit, then the version that it replaces. | Sandbox aggregate and derived keys | permit_generation names the generation and provider_permit_matches the identity before the predecessor is compared. | sandbox_transactions::image_update_permit_rules::permit_predecessor_matches
pub fn validate_permit(
    ctx: &OperationContext,
    sandbox: &Sandbox,
    target: &ImageUpdateTarget,
    rollback: Option<&ImageUpdateRollback>,
    effect: ImageUpdateEffect,
    permit: Option<&ImageUpdatePermit>,
) -> Result<(), ApplyError> {
    let generation = permit_generation(
        effect,
        target.generation,
        rollback.map(|leg| RollbackGenerations {
            suspended: leg.target_finality.suspended_generation,
            leg: leg.generation,
        }),
        || target.original_provider_generation(sandbox),
    )?
    .ok_or_else(conflict)?;
    let home = sandbox.lifecycle.home.as_ref();
    let uid = home
        .and_then(|home| home.receipt.as_ref())
        .and_then(|receipt| receipt.native_authority.as_ref())
        .map(|authority| authority.sandbox_uid.as_str())
        .ok_or_else(conflict)?;
    let Some(permit) = permit else {
        return Ok(());
    };
    let key = ctx.keys().supervisor_operation_key(effect.key());
    let transition = &permit.transition;
    check_provider_permit(
        transition,
        &ExpectedProviderPermit {
            operation_id: key.as_str(),
            action: permit_action(effect.action()),
            runtime_id: &target.original.runtime_id,
            generation: Some(generation),
            controller_uid: uid,
        },
    )
    .map_err(ApplyError::Domain)?;
    let predecessor = permit.predecessor.as_ref().map(|source| PolicyPredecessor {
        uid: &source.uid,
        resource_version: &source.resource_version,
        generation: source.generation,
        home_identity: &source.home_identity,
        image: &source.image,
    });
    let matches = permit_predecessor_matches(
        permit_action(effect.action()),
        predecessor.as_ref(),
        &ExpectedPredecessor {
            uid,
            resource_version: &transition.resource_version,
            generation,
        },
        &target.admitted(),
        || {
            home.and_then(|home| home.attachment())
                .ok_or_else(conflict)?
                .identity()
                .map_err(corrupt)
        },
    )?;
    if matches {
        Ok(())
    } else {
        Err(conflict())
    }
}

// formal: blocked — Name the field of every effect. | BSON | No choice here. | image_update_permits::a_new_update_clears_every_permit
pub fn reset_permits() -> Document {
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
    .map(|effect| (effect.field().to_owned(), Bson::String(String::new())))
    .collect()
}

// formal: blocked — Read the provider part of the target's launch permit. | BSON decoder | No choice here. | image_update_permits::a_target_ends_with_its_closed_launch
fn recorded_launch(row: &Document) -> Result<Option<RuntimeTransitionPermit>, ApplyError> {
    Ok(read_permit(row, ImageUpdateEffect::StartTarget)?.map(|permit| permit.transition))
}

// formal: blocked — Decode one optional field. | BSON decoder | No choice here. A missing field is no record. | image_update_permits::a_malformed_record_is_corrupt
pub(super) fn decoded<T: serde::de::DeserializeOwned>(
    row: &Document,
    field: &str,
) -> Result<Option<T>, ApplyError> {
    row.get(field)
        .map(|value| bson::deserialize_from_bson(value.clone()).map_err(corrupt))
        .transpose()
}

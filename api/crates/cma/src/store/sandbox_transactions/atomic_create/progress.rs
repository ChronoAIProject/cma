//! Guarded observations and dispatch markers for a cold create.
use super::*;
#[cfg(test)]
mod create_authority_tests {
    use crate::sandbox::worker::fenced_timeout::{
        OperationContext, OperationResource, QuiescenceTarget,
    };
    use crate::store::sandbox_admission::atomic_create::{
        cold_allocation_dispatch, create_slot_release,
    };
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
    use layer2_core::SandboxId;
    use mongodb::bson::doc;

    fn cold_create() -> OperationContext {
        let sandbox_id = SandboxId("sbx_fixture_create".into());
        OperationContext {
            lease: ActiveOpLease::successor(
                None,
                "fixture-create".into(),
                MajorOpKind::ProvisionSandbox,
                "fixture-member".into(),
                0,
            )
            .unwrap(),
            quiescence_target: QuiescenceTarget::Allocation {
                allocation_id: format!("sbx-{sandbox_id}"),
                claim: None,
                controller: None,
            },
            sandbox_id,
            resource: OperationResource::Sandbox,
            owner_epoch: 1,
            runtime_generation: 1,
            attempt: 0,
        }
    }

    #[test]
    fn create_dispatch_and_slot_release_keep_the_original_fence() {
        let original = cold_create();
        let dispatch = cold_allocation_dispatch(&original).unwrap();
        assert_eq!(
            dispatch,
            doc! {
                "op_id": "fixture-create",
                "origin_fence": 1_i64,
                "allocation_id": "sbx-sbx_fixture_create",
                "runtime_generation": 1_i64,
            }
        );
        let mut successor = original.clone();
        successor.lease = original
            .lease
            .take_over("fixture-successor".into(), 6_000)
            .unwrap();
        assert_eq!(cold_allocation_dispatch(&successor).unwrap(), dispatch);
        assert!(create_slot_release(&successor).is_err());
        successor.lease.phase = OpExecPhase::FencingRollback;
        let release = create_slot_release(&successor).ok().unwrap();
        assert_eq!(
            release,
            doc! {
                "owner_slot_released": true,
                "owner_slot_release_origin": {"op_id": "fixture-create", "op_fence": 1_i64},
            }
        );
        successor.sandbox_id = SandboxId("sbx_other".into());
        assert!(cold_allocation_dispatch(&successor).is_err());
    }
}

#[cfg(test)]
impl MongoSandboxStore {
    pub(crate) async fn stage_prepared_create_fixture(
        &self,
        parent: &layer2_core::sandbox::Sandbox,
        at: &str,
        commit: bool,
    ) -> crate::sandbox::worker::fenced_timeout::OperationContext {
        use crate::store::sandbox_admission::atomic_create::{
            create_admission_context, insert_create_with_guard,
        };
        use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
        use crate::store::transaction_terminal::GuardedTerminal as _;
        use layer2_core::sandbox::store::{SandboxAdmission, SandboxAdmissionName};

        let admitted_at = mongodb::bson::DateTime::now();
        let ctx = create_admission_context(self, parent, true, admitted_at).unwrap();
        let name = SandboxAdmissionName::Allocate(parent.name.clone());
        let input = SandboxAdmission::new(parent.clone(), name.clone(), 1, at.to_owned()).unwrap();
        let row = crate::store::sandboxes::admitted_sandbox_document(
            parent,
            0,
            &name,
            &input.admission_fingerprint,
        )
        .unwrap();
        let mut session = self.client.start_session().await.unwrap();
        start_transaction(&mut session).await.unwrap();
        assert!(insert_create_with_guard(
            self,
            &mut session,
            parent,
            &ctx,
            row,
            admitted_at.timestamp_millis()
        )
        .await
        .is_ok());
        assert!(self
            .stage_prepared_create_children(parent, &ctx, at, &mut session)
            .await
            .is_ok());
        if commit {
            assert!(matches!(
                commit_transaction(&mut session).await,
                CommitOutcome::Committed
            ));
        } else {
            session.abort_guarded().await.unwrap();
        }
        ctx
    }
}

#[cfg(test)]
pub(in crate::store) fn retirement_slot_release() -> mongodb::bson::Document {
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

    let lease = ActiveOpLease::successor(
        None,
        "fixture-retire".into(),
        MajorOpKind::RetireSandbox,
        "fixture-member".into(),
        0,
    )
    .unwrap();
    doc! {"$set": {
        "owner_slot_released": true,
        "owner_slot_release_origin": {"op_id": &lease.op_id, "op_fence": 1_i64},
        "op_lease": mongodb::bson::serialize_to_document(&lease).unwrap(),
    }}
}

impl MongoSandboxStore {
    /// A single majority-acknowledged CAS records possible provider dispatch.
    pub(crate) async fn begin_cold_create_allocation(
        &self,
        ctx: &OperationContext,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        self.record_cold_dispatch(
            ctx,
            ALLOCATION_DISPATCH,
            cold_allocation_dispatch(ctx)?,
            doc! {},
        )
        .await
    }

    pub(crate) async fn begin_cold_home_dispatch(
        &self,
        ctx: &OperationContext,
        request: &HomeVolumeRequest,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        let encoded = serialize_to_document(request)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        self.record_cold_dispatch(
            ctx,
            HOME_DISPATCH,
            cold_home_dispatch(ctx, request)?,
            doc! {"$expr": {"$and": [
                {"$eq": ["$record.lifecycle.home.request", {"$literal": encoded}]},
                {"$in": [{"$type": "$record.lifecycle.home.receipt"}, ["missing", "null"]]},
                {"$in": [{"$type": "$record.lifecycle.home.native_pool"}, ["missing", "null"]]},
                {"$eq": [{"$ifNull": ["$record.lifecycle.home.released", false]}, false]},
            ]}},
        )
        .await
    }

    /// Publish a provider observation while retaining the original create lease.
    pub(crate) async fn save_cold_create_progress(
        &self,
        ctx: &OperationContext,
        expected_revision: u64,
        next: &Sandbox,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        let marker = cold_allocation_dispatch(ctx)?;
        if ctx.lease.phase != OpExecPhase::Executing
            || next.id != ctx.sandbox_id
            || next.status != SandboxStatus::Provisioning
            || expected_revision.checked_add(1) != Some(next.revision)
            || next.runtime.as_ref().is_some_and(|binding| {
                binding.provision_generation != Some(ctx.runtime_generation)
                    || !binding.valid_boot_id()
            })
        {
            return Err(SandboxStoreError::InvalidTransaction(
                "invalid cold create progress",
            ));
        }
        next.validate()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let authority = sandbox_phase_filter("provisioning", ctx, OpExecPhase::Executing, true)?;
        let revision =
            signed(expected_revision, "Sandbox revision").map_err(SandboxStoreError::Corrupt)?;
        let predicate = doc! {"$and": [authority, {"$expr": {"$and": [
            {"$eq": ["$revision", revision]},
            {"$eq": ["$owner", {"$literal": next.owner.as_str()}]},
            {"$eq": ["$op_create_allocation_dispatch", {"$literal": marker}]},
            {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]},
            {"$in": [{"$type": "$record.runtime"}, ["missing", "null"]]},
        ]}}]};
        let fields = crate::store::sandboxes::sandbox_replacement_fields(next)?;
        let unavailable =
            |error: mongodb::error::Error| SandboxStoreError::Unavailable(error.to_string());
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        transition_with_fence_where(
            &self.sandboxes,
            &mut session,
            ctx.sandbox_id.as_str(),
            ctx.lease.op_fence,
            "provisioning",
            predicate,
            doc! {"$set": fields},
        )
        .await
        .map_err(|error| match error {
            GuardedWriteError::Mongo(error) => unavailable(error),
            GuardedWriteError::Invalid(message) => SandboxStoreError::Corrupt(message),
        })
    }
    async fn record_cold_dispatch(
        &self,
        ctx: &OperationContext,
        field: &str,
        intent: Document,
        effect: Document,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        if ctx.lease.phase != OpExecPhase::Executing {
            return Err(SandboxStoreError::InvalidTransaction(
                "create allocation dispatch requires an executing lease",
            ));
        }
        let marker = format!("${field}");
        let authority = sandbox_phase_filter("provisioning", ctx, OpExecPhase::Executing, true)?;
        let envelope = doc! {
            "$and": [
                authority,
                effect,
                {"$expr": {"$and": [
                    {"$in": [{"$type": "$record.runtime"}, ["missing", "null"]]},
                    {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]},
                    {"$or": [
                        {"$eq": [{"$type": &marker}, "missing"]},
                        {"$eq": [&marker, {"$literal": &intent}]},
                    ]},
                ]}},
            ],
        };
        let update = doc! {"$set": {field: intent}};
        let unavailable =
            |error: mongodb::error::Error| SandboxStoreError::Unavailable(error.to_string());
        let mut tx = self.client.start_session().await.map_err(unavailable)?;
        transition_with_fence_where(
            &self.sandboxes,
            &mut tx,
            ctx.sandbox_id.as_str(),
            ctx.lease.op_fence,
            "provisioning",
            envelope,
            update,
        )
        .await
        .map_err(|error| match error {
            GuardedWriteError::Mongo(error) => unavailable(error),
            GuardedWriteError::Invalid(message) => SandboxStoreError::Corrupt(message),
        })
    }
}

pub(in crate::store) fn cold_home_dispatch(
    ctx: &OperationContext,
    request: &HomeVolumeRequest,
) -> Result<Document, SandboxStoreError> {
    if request.sandbox_id != ctx.sandbox_id.as_str() {
        return Err(SandboxStoreError::Conflict);
    }
    let mut intent = cold_allocation_dispatch(ctx)?;
    intent.insert("request_digest", request.computed_sha256());
    Ok(intent)
}

pub(in crate::store) fn cold_allocation_dispatch(
    ctx: &OperationContext,
) -> Result<Document, SandboxStoreError> {
    let invalid = || SandboxStoreError::InvalidTransaction("invalid cold allocation dispatch");
    let QuiescenceTarget::Allocation {
        allocation_id,
        claim: None,
        controller: None,
    } = &ctx.quiescence_target
    else {
        return Err(invalid());
    };
    if ctx.lease.op_kind != MajorOpKind::ProvisionSandbox
        || !matches!(ctx.resource, OperationResource::Sandbox)
        || ctx.lease.op_id.is_empty()
        || ctx.lease.originating_fence() == 0
        || ctx.lease.originating_fence() > ctx.lease.op_fence
        || ctx.runtime_generation == 0
        || allocation_id
            != &layer2_core::operation_keys::DeterministicKeyTree::runtime_allocation_name(
                ctx.sandbox_id.as_str(),
            )
    {
        return Err(invalid());
    }
    Ok(doc! {
        "op_id": &ctx.lease.op_id,
        "origin_fence": signed(ctx.lease.originating_fence(), "origin_fence")
            .map_err(SandboxStoreError::Corrupt)?,
        "allocation_id": allocation_id,
        "runtime_generation": signed(ctx.runtime_generation, "runtime_generation")
            .map_err(SandboxStoreError::Corrupt)?,
    })
}

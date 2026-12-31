//! Build prepared Create rows for the tests of this store.

use mongodb::bson::doc;

use crate::store::MongoSandboxStore;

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
        let ctx = create_admission_context(self, parent, true, None, admitted_at).unwrap();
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
            None,
            admitted_at.timestamp_millis()
        )
        .await
        .is_ok());
        assert!(self
            .stage_prepared_create_children(parent, &ctx, None, at, &mut session)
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

mod create_authority_tests {
    use crate::sandbox::worker::fenced_timeout::{
        OperationContext, OperationResource, QuiescenceTarget,
    };
    use cma_core_store::create_rollback::create_allocation_dispatch::cold_allocation_dispatch;
    use cma_core_store::create_rollback::create_terminal::create_slot_release;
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

//! Check detached Create receiver custody on MongoDB in both phases.

use super::super::{MongoSandboxStore, OperationContext, Sandbox, SandboxStoreError};
use crate::sandbox::worker::fenced_timeout::{RollbackCause, TimeoutPersistence};
use crate::store::sandbox_mongo_integration_tests::{native_home_fixture::native_home, sandbox};
use crate::store::warm_pools_v2::adapter_contract::DetachedHomeAuthority;
use crate::store::work_schema::sandbox_phase_filter;
use cma_core_store::create_rollback::cold_receiver::cold_create_receiver_from_row;
use cma_core_store::create_rollback::home_dispatch::{cold_home_dispatch, HOME_DISPATCH};
use cma_core_store::create_rollback::terminal_receipt::DETACHED_AUTHORITY;
use cma_core_store::guarded::TransitionOutcome;
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::{RuntimeBinding, SandboxStatus};
use mongodb::bson::{self, doc, Bson, DateTime};
use mongodb::options::ReadConcern;

impl MongoSandboxStore {
    pub(crate) async fn read_executing_cold_create_receiver(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<Sandbox>, SandboxStoreError> {
        if ctx.lease.phase != OpExecPhase::Executing {
            return Ok(None);
        }
        self.read_cold_create_receiver(ctx).await
    }

    /// Qualify native receiver custody under the current Create phase, including
    /// rollback after the executing deadline closes.
    pub(crate) async fn read_cold_create_receiver(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<Sandbox>, SandboxStoreError> {
        let row = match ctx.lease.phase {
            OpExecPhase::Executing => self.executing_create_row(ctx).await?,
            OpExecPhase::FencingRollback => {
                let filter = sandbox_phase_filter("provisioning", ctx, ctx.lease.phase, true)?;
                self.sandboxes
                    .find_one(filter)
                    .read_concern(ReadConcern::majority())
                    .await
                    .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            }
        };
        row.as_ref()
            .map(|row| cold_create_receiver_from_row::<Self>(ctx, row))
            .transpose()
            .map(Option::flatten)
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn wpv2_detached_create_receiver_requires_exact_authority_in_both_phases() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let name = format!("cma_detached_receiver_{}", uuid::Uuid::new_v4().simple());
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    store.install_sandbox_admission_routing_fixture().unwrap();

    let mut parent = sandbox("sbx_detached_receiver");
    parent.status = SandboxStatus::Provisioning;
    parent.credential.key_generation = 0;
    parent.credential.delivered = false;
    parent.credential.current = None;
    let ctx = super::super::create_admission_context(&store, &parent, false, None, DateTime::now())
        .unwrap();
    let mut row = crate::store::sandboxes::sandbox_document(&parent, 0).unwrap();
    let id = parent.id.as_str();
    row.extend(doc! {
        "op_lease": bson::serialize_to_document(&ctx.lease).unwrap(),
        "shard_id": i32::from(layer2_core::sandbox_shard_id(id)),
        "owner_epoch": 1_i64,
        "runtime_generation": 1_i64,
        "op_quiescence_target": bson::serialize_to_document(&ctx.quiescence_target).unwrap(),
    });
    store.sandboxes.insert_one(row).await.unwrap();
    assert_eq!(
        store
            .core()
            .begin_journaled_cold_create_allocation(&ctx)
            .await
            .unwrap(),
        TransitionOutcome::Applied
    );

    let mut home = native_home(&parent.id);
    home.native_pool = None;
    let attachment = home.attachment().unwrap();
    let receipt = &attachment.receipt;
    let origin = receipt.native_authority.as_deref().unwrap();
    let authority = DetachedHomeAuthority {
        claim_name: origin.claim.name.clone(),
        claim_uid: origin.claim.uid.clone(),
        sandbox_name: origin.claim.sandbox_name.clone().unwrap(),
        sandbox_uid: origin.sandbox_uid.clone(),
        pvc_name: receipt.storage_reference.clone(),
        pvc_uid: origin.pvc_uid.clone(),
        pool_id: origin.claim.request.pool.config_sha256.clone(),
        image: origin.claim.request.pool.spec.image.uri.clone(),
        home_attachment: attachment.clone(),
        home_receipt: receipt.clone(),
    };
    let authority = bson::serialize_to_document(&authority).unwrap();
    let filter = doc! {"_id": id};
    store
        .sandboxes
        .update_one(
            filter.clone(),
            doc! {"$set": {DETACHED_AUTHORITY: &authority}},
        )
        .await
        .unwrap();
    assert!(store
        .read_executing_cold_create_receiver(&ctx)
        .await
        .unwrap()
        .is_none());

    let mut bound = store.read_executing_create(&ctx).await.unwrap().unwrap();
    let revision = bound.revision;
    bound.revision += 1;
    bound.lifecycle.runtime_generation_high_water = ctx.runtime_generation;
    bound.lifecycle.home = Some(Box::new(home));
    bound.runtime = Some(RuntimeBinding {
        runtime_id: format!(
            "agent-sandbox:{}:{}",
            origin.claim.sandbox_name.as_deref().unwrap(),
            origin.sandbox_uid
        ),
        runtime_version: origin.claim.request.pool.spec.image.uri.clone(),
        provision_generation: Some(ctx.runtime_generation),
        boot_id: Some("a".repeat(32)),
        bound_at: layer2_core::now_rfc3339(),
    });
    assert_eq!(
        store
            .core()
            .save_cold_create_progress(
                &ctx,
                revision,
                &bound,
                crate::store::sandbox_replacement_fields
            )
            .await
            .unwrap(),
        TransitionOutcome::Applied
    );
    let observed = store
        .read_executing_cold_create_receiver(&ctx)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(observed.runtime, bound.runtime);
    assert_eq!(observed.lifecycle.home, bound.lifecycle.home);
    let (current, now, held) = store
        .receiver_operation_observation(&ctx)
        .await
        .unwrap()
        .unwrap();
    assert!(now < current.lease.deadline_at_ms);
    let held = held.unwrap();
    let receiver = cold_create_receiver_from_row::<MongoSandboxStore>(&current, &held)
        .unwrap()
        .unwrap();
    assert_eq!(receiver, observed);

    for key in authority.keys() {
        let mut damaged = authority.clone();
        damaged.insert(key, "mismatched");
        store
            .sandboxes
            .update_one(filter.clone(), doc! {"$set": {DETACHED_AUTHORITY: damaged}})
            .await
            .unwrap();
        assert!(
            matches!(
                store.read_executing_cold_create_receiver(&ctx).await,
                Err(SandboxStoreError::Corrupt(_))
            ),
            "{key}"
        );
    }
    store
        .sandboxes
        .update_one(
            filter.clone(),
            doc! {"$set": {DETACHED_AUTHORITY: authority}},
        )
        .await
        .unwrap();
    let phases = store.sandbox_phases("provisioning");
    assert!(matches!(
        phases
            .mark_fencing_rollback(&ctx, Some(RollbackCause::EffectRefused))
            .await
            .unwrap(),
        crate::sandbox::worker::fenced_timeout::Confirmed::Applied(RollbackCause::EffectRefused)
    ));
    let mut rollback = ctx.clone();
    rollback.lease.phase = OpExecPhase::FencingRollback;
    let (_, _, superseded) = store
        .receiver_operation_observation(&ctx)
        .await
        .unwrap()
        .unwrap();
    assert!(superseded.is_none());
    let (current, _, held) = store
        .receiver_operation_observation(&rollback)
        .await
        .unwrap()
        .unwrap();
    let receiver = cold_create_receiver_from_row::<MongoSandboxStore>(&current, &held.unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(receiver.runtime, bound.runtime);
    assert!(store
        .read_executing_cold_create_receiver(&ctx)
        .await
        .unwrap()
        .is_none());
    let observed = store
        .read_cold_create_receiver(&rollback)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(observed.runtime, bound.runtime);
    let valid =
        cold_home_dispatch(&rollback, &bound.lifecycle.home.as_deref().unwrap().request).unwrap();
    for invalid in [
        Bson::String("malformed".into()),
        Bson::Document(doc! {"wrong": true}),
    ] {
        store
            .sandboxes
            .update_one(filter.clone(), doc! {"$set": {HOME_DISPATCH: invalid}})
            .await
            .unwrap();
        assert!(matches!(
            store.read_cold_create_receiver(&rollback).await,
            Err(SandboxStoreError::Conflict)
        ));
    }
    store
        .sandboxes
        .update_one(filter, doc! {"$set": {HOME_DISPATCH: valid}})
        .await
        .unwrap();
    assert!(store
        .read_cold_create_receiver(&rollback)
        .await
        .unwrap()
        .is_some());
    client.database(&name).drop().await.unwrap();
}

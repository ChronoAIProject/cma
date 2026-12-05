use super::{
    cold_allocation_dispatch_forms, cold_home_dispatch, sandbox_phase_filter, MongoSandboxStore,
    OperationContext, Sandbox, SandboxStoreError, ALLOCATION_DISPATCH, HOME_DISPATCH,
};
use crate::store::warm_pools_v2::adapter_contract::DetachedHomeAuthority;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use mongodb::bson::{self, Bson, Document};
use mongodb::options::ReadConcern;

const DETACHED_AUTHORITY: &str = "warm_pool_v2_detached_authority";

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
        if ctx.lease.op_kind != MajorOpKind::ProvisionSandbox {
            return Ok(None);
        }
        let expected = cold_allocation_dispatch_forms(ctx)?;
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
            .map(|row| qualify_cold_receiver(row, &expected, ctx))
            .transpose()
            .map(Option::flatten)
    }
}

fn qualify_cold_receiver(
    row: &Document,
    expected: &[Document; 2],
    ctx: &OperationContext,
) -> Result<Option<Sandbox>, SandboxStoreError> {
    let detached = row.contains_key(DETACHED_AUTHORITY);
    if !row
        .get_document(ALLOCATION_DISPATCH)
        .is_ok_and(|marker| expected.contains(marker))
    {
        return if detached {
            Err(invalid_detached_authority())
        } else {
            Ok(None)
        };
    }

    let parent = crate::store::sandboxes::read_sandbox(row)?;
    if ctx.lease.phase == OpExecPhase::FencingRollback {
        // Match read_rollback_create's optional Home dispatch proof on this row.
        match row.get(HOME_DISPATCH) {
            None => {}
            Some(Bson::Document(marker)) => {
                let home = parent
                    .lifecycle
                    .home
                    .as_deref()
                    .ok_or(SandboxStoreError::Conflict)?;
                if marker != &cold_home_dispatch(ctx, &home.request)? {
                    return Err(SandboxStoreError::Conflict);
                }
            }
            Some(_) => return Err(SandboxStoreError::Conflict),
        }
    }
    let Some(home) = parent
        .lifecycle
        .home
        .as_deref()
        .filter(|home| !home.released)
    else {
        return Ok(None);
    };
    let (Some(receipt), Some(binding)) = (home.receipt.as_ref(), parent.runtime.as_ref()) else {
        return Ok(None);
    };
    let Some(origin) = receipt.native_authority.as_deref() else {
        return if detached {
            Err(invalid_detached_authority())
        } else {
            Ok(None)
        };
    };
    if binding.provision_generation != Some(ctx.runtime_generation)
        || !binding.valid_boot_id()
        || home.validate(&parent.id).is_err()
    {
        return if detached {
            Err(invalid_detached_authority())
        } else {
            Ok(None)
        };
    }
    if detached {
        let authority: DetachedHomeAuthority = bson::deserialize_from_document(
            row.get_document(DETACHED_AUTHORITY)
                .map_err(|_| invalid_detached_authority())?
                .clone(),
        )
        .map_err(|_| invalid_detached_authority())?;
        let claim = &origin.claim;
        if home.native_pool.is_some()
            || authority.home_attachment.request != home.request
            || &authority.home_attachment.receipt != receipt
            || &authority.home_receipt != receipt
            || claim.request.runtime_generation != ctx.runtime_generation
            || claim.request.validate().is_err()
            || claim.name.is_empty()
            || claim.uid.is_empty()
            || claim.resource_version.is_empty()
            || origin.sandbox_uid.is_empty()
            || authority.claim_name != claim.name
            || authority.claim_uid != claim.uid
            || claim.sandbox_name.as_deref() != Some(authority.sandbox_name.as_str())
            || authority.sandbox_uid != origin.sandbox_uid
            || authority.pvc_name != receipt.storage_reference
            || authority.pvc_uid != origin.pvc_uid
            || authority.pool_id != claim.request.pool.config_sha256
            || authority.image != claim.request.pool.spec.image.uri
            || authority.image != binding.runtime_version
            || binding.runtime_id
                != format!(
                    "agent-sandbox:{}:{}",
                    authority.sandbox_name, origin.sandbox_uid
                )
        {
            return Err(invalid_detached_authority());
        }
        return Ok(Some(parent));
    }

    let Some(pool) = home.native_pool.as_deref() else {
        return Ok(None);
    };
    let Some(claim) = pool.claim.as_ref() else {
        return Ok(None);
    };
    let matches = !pool.cleaned
        && pool.cleanup.is_none()
        && claim.request.runtime_generation == ctx.runtime_generation
        && claim.uid == origin.claim.uid
        && claim.name == origin.claim.name
        && claim.request == origin.claim.request
        && claim.sandbox_name == origin.claim.sandbox_name;
    Ok(matches.then_some(parent))
}

fn invalid_detached_authority() -> SandboxStoreError {
    SandboxStoreError::Corrupt(
        "detached Create receiver authority disagrees with its allocation".into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::worker::fenced_timeout::{RollbackCause, TimeoutPersistence};
    use crate::store::sandbox_mongo_integration_tests::{
        native_home_fixture::native_home, sandbox,
    };
    use cma_am_mongo_primitives::guarded::TransitionOutcome;
    use layer2_core::sandbox::{RuntimeBinding, SandboxStatus};
    use mongodb::bson::{doc, DateTime};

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
        let ctx =
            super::super::create_admission_context(&store, &parent, false, None, DateTime::now())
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
                .save_cold_create_progress(&ctx, revision, &bound)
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
            crate::sandbox::worker::fenced_timeout::Confirmed::Applied(
                RollbackCause::EffectRefused
            )
        ));
        let mut rollback = ctx.clone();
        rollback.lease.phase = OpExecPhase::FencingRollback;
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
            cold_home_dispatch(&rollback, &bound.lifecycle.home.as_deref().unwrap().request)
                .unwrap();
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
}

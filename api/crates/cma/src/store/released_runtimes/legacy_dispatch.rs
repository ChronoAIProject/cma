//! Preserve an exact generation image across unresolved dispatches and rollouts.
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{Sandbox, SandboxStatus};

use super::*;
use crate::store::sandbox_mongo::MongoSandboxStore;

const DISPATCH: &str = "initial_runtime_dispatch";

pub(in crate::store) async fn reserve_initial_runtime_image(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    generation: u64,
    image: &str,
) -> Result<String, SandboxStoreError> {
    if store.released_lanes.is_none() {
        return Ok(image.into());
    }
    let generation = revision(generation)?;
    let filter = doc! {"_id": sandbox.id.as_str(), "revision": revision(sandbox.revision)?};
    let row = store
        .sandboxes
        .find_one(filter.clone())
        .await
        .map_err(unavailable)?
        .ok_or(SandboxStoreError::Conflict)?;
    if let Ok(dispatch) = row.get_document(DISPATCH) {
        let known = dispatch.get_i64("generation").map_err(|_| corrupt())?;
        if known == generation {
            return dispatch
                .get_str("image")
                .map(str::to_owned)
                .map_err(|_| corrupt());
        }
        if known > generation {
            return Err(SandboxStoreError::Conflict);
        }
    }
    // A compatible first claim persists its pin in the claim transaction.
    // An absent pin here is an unresolved pre-upgrade dispatch.
    tracing::warn!(sandbox_id = %sandbox.id, generation, "unbound initial runtime dispatch needs reconciliation");
    Err(SandboxStoreError::Conflict)
}

pub(in crate::store) fn pin_first_dispatch(
    store: &MongoSandboxStore,
    current: &mongodb::bson::Document,
    parent: &Sandbox,
    fields: &mut mongodb::bson::Document,
) -> Result<(), SandboxStoreError> {
    if store.released_lanes.is_none()
        || current.contains_key(DISPATCH)
        || parent.status != SandboxStatus::Provisioning
        || parent.runtime.is_some()
        || current.contains_key("op_lease")
        || parent.operation_lease().is_some()
        || parent.work.next_fence != 1
        || parent.work.attempts != 0
        || parent.profile.content.runtime_image.is_some()
    {
        return Ok(());
    }
    let image = store
        .managed_runtime_version
        .as_deref()
        .ok_or_else(corrupt)?;
    fields.insert(
        DISPATCH,
        doc! {
            "generation": revision(parent.lifecycle.runtime_generation_high_water.max(1))?,
            "image": image,
        },
    );
    Ok(())
}

pub(in crate::store) fn pin_replacement_dispatch(
    store: &MongoSandboxStore,
    parent: &Sandbox,
    next: &Sandbox,
    fields: &mut mongodb::bson::Document,
) -> Result<(), SandboxStoreError> {
    let Some(original) = &parent.runtime else {
        return Ok(());
    };
    let generation = next.lifecycle.runtime_generation_high_water;
    if store.released_lanes.is_none()
        || provisioning_lease(parent).is_none()
        || provisioning_lease(parent) != provisioning_lease(next)
        || next.runtime.is_some()
        || next.profile.content.runtime_image.is_some()
        || next
            .lifecycle
            .home
            .as_ref()
            .is_some_and(|home| home.native_pool.is_some())
        || parent
            .lifecycle
            .runtime_generation_high_water
            .checked_add(1)
            != Some(generation)
    {
        return Ok(());
    }
    // The prior binding names the exact non-native image. The replacement
    // generation starts here, so store its pin before any worker can dispatch.
    fields.insert(
        DISPATCH,
        doc! {
            "generation": revision(generation)?,
            "image": &original.runtime_version,
        },
    );
    Ok(())
}

fn provisioning_lease(sandbox: &Sandbox) -> Option<&ActiveOpLease> {
    sandbox.in_flight_operation().filter(|lease| {
        lease.op_kind == MajorOpKind::ProvisionSandbox && lease.phase == OpExecPhase::Executing
    })
}

impl MongoReleasedRuntimes {
    pub(crate) async fn unresolved_legacy_dispatches(
        &self,
        session: &mut ClientSession,
    ) -> Result<bool, SandboxStoreError> {
        let sandboxes: Collection<mongodb::bson::Document> =
            majority_collection(&self.database, "sandboxes");
        let row = sandboxes
            .find_one(doc! {
                "status": "provisioning",
                "record.profile.content.runtime_image": mongodb::bson::Bson::Null,
                "record.lifecycle.home.native_pool": mongodb::bson::Bson::Null,
                "record.runtime": mongodb::bson::Bson::Null,
                DISPATCH: {"$exists":false},
                "$or": [
                    {"op_lease.op_kind": "provision_sandbox"},
                    {
                        "op_lease": mongodb::bson::Bson::Null,
                        "record.work.step.kind": "provision_runtime",
                        "$or": [
                            {"record.work.next_fence": {"$gt": 1}},
                            {"record.work.attempts": {"$gt": 0}},
                        ],
                    },
                ],
            })
            .projection(doc! {"_id": 1})
            .session(session)
            .await
            .map_err(unavailable)?;
        Ok(row.is_some())
    }
}

fn corrupt() -> SandboxStoreError {
    SandboxStoreError::Corrupt("invalid retained initial runtime dispatch".into())
}

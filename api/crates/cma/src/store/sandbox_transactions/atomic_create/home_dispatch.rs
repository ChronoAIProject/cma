//! Only the worker that creates the dispatch marker can issue the original POST.
use super::*;

pub(in crate::store) fn single_home_dispatch(mut marker: Document) -> Document {
    marker.insert("single_post", true);
    marker
}

pub(in crate::store) fn home_dispatch_matches(marker: &Document, plain: &Document) -> bool {
    marker == plain || marker == &single_home_dispatch(plain.clone())
}

pub(crate) enum HomeDispatch {
    First,
    Observe,
    Accepted(Box<layer3_adapter::HomeProvisionReceipt>),
}

pub(super) fn outstanding_debt(
    ctx: &OperationContext,
    request: &HomeVolumeRequest,
) -> PendingIntent {
    use crate::store::outbox_debts::{DispatchedHome, HomeReleaseTarget};
    let original = DispatchedHome {
        request: request.clone(),
        operation_id: ctx.lease.op_id.clone(),
        origin_fence: ctx.lease.originating_fence(),
        runtime_generation: ctx.runtime_generation,
    };
    PendingIntent::HomeReleaseGroup(vec![HomeReleaseTarget::Dispatched(Box::new(original))])
}

impl MongoSandboxStore {
    pub(crate) async fn dispatch_cold_home(
        &self,
        ctx: &OperationContext,
        request: &HomeVolumeRequest,
    ) -> Result<Option<HomeDispatch>, SandboxStoreError> {
        if ctx.lease.phase != OpExecPhase::Executing {
            return Err(SandboxStoreError::Conflict);
        }
        let plain = cold_home_dispatch(ctx, request)?;
        let single = single_home_dispatch(plain.clone());
        let encoded = serialize_to_document(request)
            .map_err(|e| SandboxStoreError::Corrupt(e.to_string()))?;
        let authority = sandbox_phase_filter("provisioning", ctx, OpExecPhase::Executing, true)?;
        let current = doc! {"$and":[authority, {"$expr":{"$and":[
            {"$lt":[{"$toLong":"$$NOW"},"$op_lease.deadline_at_ms"]},
            {"$in":[{"$type":"$record.runtime"},["null","missing"]]},
            {"$eq":["$record.lifecycle.home.request",{"$literal":encoded}]},
            {"$in":[{"$type":"$record.lifecycle.home.receipt"},["null","missing"]]},
            {"$in":[{"$type":"$record.lifecycle.home.native_pool"},["null","missing"]]},
            {"$eq":[{"$type":"$warm_pool_v2_detached_authority"},"missing"]},
            {"$eq":[{"$ifNull":["$record.lifecycle.home.released",false]},false]}
        ]}}]};
        let mut first = current.clone();
        first.insert(HOME_DISPATCH, doc! {"$exists":false});
        first.insert(HOME_ACK, doc! {"$exists":false});
        let unavailable = |e: mongodb::error::Error| SandboxStoreError::Unavailable(e.to_string());
        if self
            .sandboxes
            .update_one(
                first,
                doc! {"$set":{HOME_DISPATCH:&single, HOME_SINGLE_SEND_ORIGIN:&single}},
            )
            .await
            .map_err(unavailable)?
            .matched_count
            == 1
        {
            return Ok(Some(HomeDispatch::First));
        }
        // A lost write acknowledgement returns above. A later invocation must
        // classify the durable marker before it is allowed into the provider.
        let row = self
            .sandboxes
            .find_one(current)
            .projection(doc! {HOME_DISPATCH:1,HOME_ACK:1})
            .read_concern(mongodb::options::ReadConcern::majority())
            .await
            .map_err(unavailable)?;
        row.map(|row| replay_dispatch(&row, &plain, ctx, request))
            .transpose()
    }

    #[cfg(test)]
    pub(crate) async fn begin_cold_home_dispatch(
        &self,
        ctx: &OperationContext,
        request: &HomeVolumeRequest,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        Ok(if self.dispatch_cold_home(ctx, request).await?.is_some() {
            TransitionOutcome::Applied
        } else {
            TransitionOutcome::Superseded
        })
    }

    pub(crate) async fn expired_unbound_home(
        &self,
        ctx: &OperationContext,
        request: &HomeVolumeRequest,
    ) -> Result<bool, SandboxStoreError> {
        if ctx.lease.op_kind != MajorOpKind::ProvisionSandbox || request.policy.is_native_vct() {
            return Ok(false);
        }
        let marker = single_home_dispatch(cold_home_dispatch(ctx, request)?);
        let authority =
            sandbox_phase_filter("provisioning", ctx, OpExecPhase::FencingRollback, true)?;
        let pending = doc! {
            HOME_DISPATCH: &marker, HOME_SINGLE_SEND_ORIGIN: &marker,
            HOME_ACK: {"$exists":false}, "op_create_provider_posts":{"$exists":false},
            "record.runtime":mongodb::bson::Bson::Null,
            "record.lifecycle.home.receipt":mongodb::bson::Bson::Null,
            "$expr":{"$gte":[{"$toLong":"$$NOW"}, "$op_lease.deadline_at_ms"]},
        };
        Ok(self
            .sandboxes
            .find_one(doc! {"$and":[authority,pending]})
            .projection(doc! {"_id":1})
            .read_concern(mongodb::options::ReadConcern::majority())
            .await
            .map_err(|e| SandboxStoreError::Unavailable(e.to_string()))?
            .is_some())
    }

    /// A superseded worker may contribute evidence, but cannot publish its old Home.
    pub(crate) async fn retain_home_ack(
        &self,
        ctx: &OperationContext,
        owner: &str,
        ack: &layer3_adapter::HomeProvisionReceipt,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        let marker = single_home_dispatch(cold_home_dispatch(ctx, &ack.home().request)?);
        let fence = signed(ctx.lease.originating_fence(), "origin_fence")
            .map_err(SandboxStoreError::Corrupt)?;
        // A fenced Create may still receive its sole POST reply after rollback.
        // It must match the bound UID, or the original unbound request.
        if !ack.matches_original(&ack.home().request, &ctx.lease.op_id)
            || ack.home().request.sandbox_id != ctx.sandbox_id.as_str()
        {
            return Err(SandboxStoreError::Conflict);
        }
        let request = serialize_to_document(&ack.home().request)
            .map_err(|e| SandboxStoreError::Corrupt(e.to_string()))?;
        let bound = serialize_to_document(&ack.home().receipt)
            .map_err(|e| SandboxStoreError::Corrupt(e.to_string()))?;
        let custody = doc! {"_id":ctx.sandbox_id.as_str(),"owner":owner, HOME_DISPATCH:&marker,
        "$or":[{"status":"provisioning","op_lease.op_id": &ctx.lease.op_id}, {
            "status":"failed", "record.status":"failed", "op_lease.op_kind":"provision_sandbox",
            "op_lease.op_id":&ctx.lease.op_id, "op_lease.phase":"fencing_rollback",
            HOME_SINGLE_SEND_ORIGIN:&marker, "record.lifecycle.home.request":request,
            "record.lifecycle.home.receipt":{"$in":[bound, mongodb::bson::Bson::Null]},
            "record.lifecycle.home.native_pool":mongodb::bson::Bson::Null,
            "record.lifecycle.home.released":{"$ne":true},
            "$expr":{"$and":[
                {"$eq":["$op_terminal_result.op_fence","$op_lease.op_fence"]},
                {"$eq":[{"$ifNull":["$op_lease.admitted_fence","$op_lease.op_fence"]},fence]}
            ]}
        }, {
            "status":"retiring","op_lease.op_kind":"retire_sandbox",
            "$expr":{"$gt":[{"$ifNull":["$op_lease.admitted_fence","$op_lease.op_fence"]},fence]}
        }]};
        let ack =
            serialize_to_document(ack).map_err(|e| SandboxStoreError::Corrupt(e.to_string()))?;
        let guard =
            doc! {"$and":[&custody, {"$or":[{HOME_ACK:{"$exists":false}},{HOME_ACK:&ack}]}]};
        let unavailable = |e: mongodb::error::Error| SandboxStoreError::Unavailable(e.to_string());
        let written = self
            .sandboxes
            .update_one(guard, doc! {"$set":{HOME_ACK:ack}})
            .await
            .map_err(unavailable)?;
        if written.matched_count == 1 {
            return Ok(TransitionOutcome::Applied);
        }
        if self
            .sandboxes
            .find_one(custody)
            .projection(doc! {"_id":1})
            .read_concern(mongodb::options::ReadConcern::majority())
            .await
            .map_err(unavailable)?
            .is_some()
        {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(TransitionOutcome::Superseded)
    }
}

/// Compute follows the majority-acknowledged Home bind. A late POST receipt may
/// survive the lost executing lease, but cannot by itself advance that bind.
pub(super) fn unbound_original(
    row: &Document,
    ctx: &OperationContext,
) -> Result<Option<HomeDispatch>, SandboxStoreError> {
    if !row.contains_key(HOME_SINGLE_SEND_ORIGIN) {
        return Ok(None);
    }
    let raw = row
        .get_document("record")
        .and_then(|r| r.get_document("lifecycle"))
        .and_then(|l| l.get_document("home"))
        .map_err(|_| SandboxStoreError::Conflict)?;
    let home: SandboxHome = mongodb::bson::deserialize_from_document(raw.clone())
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    if home.released
        || home.receipt.is_some()
        || home.native_pool.is_some()
        || home.request.policy.is_native_vct()
    {
        return Ok(None);
    }
    let plain = cold_home_dispatch(ctx, &home.request)?;
    let expected = single_home_dispatch(plain.clone());
    if row.get_document(HOME_DISPATCH).ok() != Some(&expected)
        || row.get_document(HOME_SINGLE_SEND_ORIGIN).ok() != Some(&expected)
    {
        return Ok(None);
    }
    replay_dispatch(row, &plain, ctx, &home.request).map(Some)
}

fn replay_dispatch(
    row: &Document,
    plain: &Document,
    ctx: &OperationContext,
    request: &HomeVolumeRequest,
) -> Result<HomeDispatch, SandboxStoreError> {
    let marker = row
        .get_document(HOME_DISPATCH)
        .map_err(|_| SandboxStoreError::Conflict)?;
    if !home_dispatch_matches(marker, plain) {
        return Err(SandboxStoreError::Conflict);
    }
    if !row.contains_key(HOME_ACK) {
        return Ok(HomeDispatch::Observe);
    }
    let ack: layer3_adapter::HomeProvisionReceipt = mongodb::bson::deserialize_from_document(
        row.get_document(HOME_ACK)
            .map_err(|_| SandboxStoreError::Conflict)?
            .clone(),
    )
    .map_err(|e| SandboxStoreError::Corrupt(e.to_string()))?;
    if marker == plain || !ack.matches_original(request, &ctx.lease.op_id) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(HomeDispatch::Accepted(Box::new(ack)))
}

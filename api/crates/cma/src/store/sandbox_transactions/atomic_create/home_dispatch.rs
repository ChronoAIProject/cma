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
        // A journaled compute rollback can publish Failed while the original PVC
        // response is in flight. Only its already-bound UID may receive that ACK.
        let bound = serialize_to_document(&ack.home().receipt)
            .map_err(|e| SandboxStoreError::Corrupt(e.to_string()))?;
        let custody = doc! {"_id":ctx.sandbox_id.as_str(),"owner":owner, HOME_DISPATCH:&marker,
        "$or":[{"status":"provisioning","op_lease.op_id": &ctx.lease.op_id}, {
            "status":"failed", "record.status":"failed", "op_lease.op_kind":"provision_sandbox",
            "op_lease.op_id":&ctx.lease.op_id, "op_lease.phase":"fencing_rollback",
            HOME_SINGLE_SEND_ORIGIN:&marker, "record.lifecycle.home.receipt":bound,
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
pub(super) fn unbound_original_ack(
    row: &Document,
    ctx: &OperationContext,
) -> Result<Option<layer3_adapter::HomeProvisionReceipt>, SandboxStoreError> {
    if !row.contains_key(HOME_ACK) || !row.contains_key(HOME_SINGLE_SEND_ORIGIN) {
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
    match replay_dispatch(row, &plain, ctx, &home.request)? {
        HomeDispatch::Accepted(ack) => Ok(Some(*ack)),
        _ => Ok(None),
    }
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

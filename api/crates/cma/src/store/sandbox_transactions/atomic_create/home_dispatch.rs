//! A replay may provision normally, but only a sole POST can pay a late retirement debt.
use super::*;

pub(in crate::store) fn single_home_dispatch(mut marker: Document) -> Document {
    marker.insert("single_post", true);
    marker
}

pub(in crate::store) fn home_dispatch_matches(marker: &Document, plain: &Document) -> bool {
    marker == plain || marker == &single_home_dispatch(plain.clone())
}

impl MongoSandboxStore {
    pub(crate) async fn dispatch_cold_home(
        &self,
        ctx: &OperationContext,
        request: &HomeVolumeRequest,
    ) -> Result<Option<bool>, SandboxStoreError> {
        if ctx.lease.phase != OpExecPhase::Executing {
            return Err(SandboxStoreError::Conflict);
        }
        let plain = cold_home_dispatch(ctx, request)?;
        let single = single_home_dispatch(plain.clone());
        let encoded = serialize_to_document(request)
            .map_err(|e| SandboxStoreError::Corrupt(e.to_string()))?;
        let authority = sandbox_phase_filter("provisioning", ctx, OpExecPhase::Executing, true)?;
        let missing = doc! {"$eq": [{"$type": "$op_create_home_dispatch"}, "missing"]};
        // An older writer only accepts its exact plain marker. A newer replay
        // downgrades to that form before issuing a second possible POST.
        let filter = doc! {"$and": [authority, {"$expr": {"$and": [
            {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]},
            {"$in": [{"$type": "$record.runtime"}, ["missing", "null"]]},
            {"$eq": ["$record.lifecycle.home.request", {"$literal": encoded}]},
            {"$in": [{"$type": "$record.lifecycle.home.receipt"}, ["missing", "null"]]},
            {"$in": [{"$type": "$record.lifecycle.home.native_pool"}, ["missing", "null"]]},
            {"$eq": [{"$type": "$warm_pool_v2_detached_authority"}, "missing"]},
            {"$eq": [{"$ifNull": ["$record.lifecycle.home.released", false]}, false]},
            {"$or": [missing.clone(), {"$in": ["$op_create_home_dispatch", {"$literal": [plain.clone(),single.clone()]}]}]}
        ]}}]};
        let previous = self
            .sandboxes
            .find_one_and_update(
                filter,
                vec![doc! {"$set":{
                    HOME_DISPATCH: {"$cond": [missing, {"$literal":single}, {"$literal":plain}]}
                }}],
            )
            .projection(doc! {HOME_DISPATCH:1})
            .await
            .map_err(|e| SandboxStoreError::Unavailable(e.to_string()))?;
        Ok(previous.map(|row| !row.contains_key(HOME_DISPATCH)))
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

    pub(crate) async fn retain_home_ack(
        &self,
        ctx: &OperationContext,
        home: &HomeVolumeRequest,
        receipt: &layer3_adapter::HomeProvisionReceipt,
    ) -> Result<(), SandboxStoreError> {
        if receipt.validate().is_err()
            || receipt.operation_id() != ctx.lease.op_id
            || receipt.home().request != *home
            || home.scope.as_ref() != Some(receipt.provider_scope())
            || receipt.home().receipt.native_authority.is_some()
        {
            return Err(SandboxStoreError::Conflict);
        }
        let ack = serialize_to_document(receipt)
            .map_err(|e| SandboxStoreError::Corrupt(e.to_string()))?;
        // Only evidence is writable after preemption. Never restore the old lease or Home.
        self.sandboxes.update_one(doc!{
            "_id":ctx.sandbox_id.as_str(), HOME_DISPATCH:single_home_dispatch(cold_home_dispatch(ctx,home)?),
            "$or":[{"op_create_home_ack":{"$exists":false}}, {"op_create_home_ack":&ack}]
        }, doc!{"$set":{"op_create_home_ack":ack}}).await.map_err(|e| SandboxStoreError::Unavailable(e.to_string()))?;
        Ok(())
    }
}

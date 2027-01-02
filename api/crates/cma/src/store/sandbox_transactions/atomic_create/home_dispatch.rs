//! Only the worker that creates the dispatch marker can issue the original POST.
use super::*;
use cma_operation_runner::fenced_timeout::cold_home_marker_observation::{
    cold_home_marker_fields, cold_home_marker_observation,
};
use cma_operation_runner::fenced_timeout::cold_home_marker_rules::ColdHomeMarkerIdentity;
use cma_operation_runner::fenced_timeout::provision_store_rules::{
    cold_home_ack_write, cold_home_grant, cold_home_replay, ColdHomeAck, ColdHomeAckObservation,
    ColdHomeAckWrite, ColdHomeGrant, ColdHomeGrantObservation, ColdHomeMarker, ColdHomeReplay,
};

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
        if cold_home_grant::<Document>(ColdHomeGrantObservation::Phase(ctx.lease.phase))
            != ColdHomeGrant::Write
        {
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
        let written = self
            .sandboxes
            .update_one(
                first,
                doc! {"$set":{HOME_DISPATCH:&single, HOME_SINGLE_SEND_ORIGIN:&single}},
            )
            .await
            .map_err(unavailable)?;
        if cold_home_grant::<Document>(ColdHomeGrantObservation::WriteMatched(
            written.matched_count,
        )) == ColdHomeGrant::First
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
        match cold_home_grant(ColdHomeGrantObservation::Read(row)) {
            ColdHomeGrant::Replay(row) => replay_dispatch(&row, &plain, ctx, request).map(Some),
            ColdHomeGrant::NoGrant => Ok(None),
            _ => unreachable!("a Home grant lookup returns its row or absence"),
        }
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
        if cold_home_ack_write(ColdHomeAckObservation::WriteMatched(written.matched_count))
            == ColdHomeAckWrite::Retained
        {
            return Ok(TransitionOutcome::Applied);
        }
        let held = self
            .sandboxes
            .find_one(custody)
            .projection(doc! {"_id":1})
            .read_concern(mongodb::options::ReadConcern::majority())
            .await
            .map_err(unavailable)?;
        match cold_home_ack_write(ColdHomeAckObservation::CustodyFound(held.is_some())) {
            ColdHomeAckWrite::Conflict => Err(SandboxStoreError::Conflict),
            ColdHomeAckWrite::Superseded => Ok(TransitionOutcome::Superseded),
            _ => unreachable!("a Home custody read classifies only a missed acknowledgement"),
        }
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

// formal: blocked — Decode the stored acknowledgement only when the original Home marker permits a read. | BSON and typed provider acknowledgement | cold_home_replay gives decode and verify order; home_provision_original qualifies the actual decoded acknowledgement against its original request. | sandbox::worker_tests::home_tests::preflight_takeover::outstanding_home_post_and_scoped_absence_never_grant_a_second_post
fn replay_dispatch(
    row: &Document,
    plain: &Document,
    ctx: &OperationContext,
    request: &HomeVolumeRequest,
) -> Result<HomeDispatch, SandboxStoreError> {
    let marker = row
        .get_document(HOME_DISPATCH)
        .map_err(|_| SandboxStoreError::Conflict)?;
    let marker = observed_cold_home_marker(plain, marker);
    let stored = if row.contains_key(HOME_ACK) {
        ColdHomeAck::Stored
    } else {
        ColdHomeAck::Absent
    };
    match cold_home_replay(marker, stored) {
        ColdHomeReplay::Observe => return Ok(HomeDispatch::Observe),
        ColdHomeReplay::Decode => {}
        _ => return Err(SandboxStoreError::Conflict),
    }
    let ack: layer3_adapter::HomeProvisionReceipt = mongodb::bson::deserialize_from_document(
        row.get_document(HOME_ACK)
            .map_err(|_| SandboxStoreError::Conflict)?
            .clone(),
    )
    .map_err(|e| SandboxStoreError::Corrupt(e.to_string()))?;
    match cold_home_replay(marker, ColdHomeAck::Decoded) {
        ColdHomeReplay::VerifyOriginal => {
            let exact = ack.matches_original(request, &ctx.lease.op_id);
            match cold_home_replay(marker, ColdHomeAck::Qualified(exact)) {
                ColdHomeReplay::Accept => Ok(HomeDispatch::Accepted(Box::new(ack))),
                _ => Err(SandboxStoreError::Conflict),
            }
        }
        _ => Err(SandboxStoreError::Conflict),
    }
}

/// Interpret the exact two persisted forms originally recognized by BSON equality.
// formal: blocked — Observe both concrete immutable marker documents before classifying dispatch custody. | BSON field accessors | cold_home_marker_fields consumes the original getter Results and cold_home_marker_observation rejects malformed identity or single-send field before exact classification. | store::sandbox_admission::atomic_create::home_dispatch::marker_tests::cold_home_marker_projection_agrees_with_bson_equality
pub(super) fn observed_cold_home_marker(
    expected: &Document,
    retained: &Document,
) -> ColdHomeMarker {
    let expected_identity = home_marker_identity(expected);
    let retained_identity = home_marker_identity(retained);
    let single_send = retained.get("single_post").map(|value| match value {
        mongodb::bson::Bson::Boolean(value) => Ok(*value),
        _ => Err(()),
    });
    cold_home_marker_observation(
        expected_identity,
        retained_identity,
        retained.len(),
        single_send,
    )
}

// formal: blocked — Read five immutable BSON fields without interpreting absence or wrong type locally. | BSON typed getters | cold_home_marker_fields selects the original payload only when all five getters succeed. | store::sandbox_admission::atomic_create::home_dispatch::marker_tests::cold_home_marker_projection_agrees_with_bson_equality
fn home_marker_identity(marker: &Document) -> Option<ColdHomeMarkerIdentity<'_>> {
    cold_home_marker_fields(
        marker.get_str("op_id"),
        marker.get_i64("origin_fence"),
        marker.get_str("allocation_id"),
        marker.get_i64("runtime_generation"),
        marker.get_str("request_digest"),
    )
}

#[cfg(test)]
mod marker_tests {
    use super::*;

    #[test]
    fn cold_home_marker_projection_agrees_with_bson_equality() {
        let original = doc! {
            "op_id": "fixture",
            "origin_fence": 17_i64,
            "allocation_id": "fixture-allocation",
            "runtime_generation": 3_i64,
            "request_digest": "fixture-digest",
        };
        let single = single_home_dispatch(original.clone());
        for retained in [
            original.clone(),
            single.clone(),
            doc! {},
            doc! {
                "request_digest": "fixture-digest",
                "runtime_generation": 3_i64,
                "allocation_id": "fixture-allocation",
                "origin_fence": 17_i64,
                "op_id": "fixture",
            },
        ] {
            assert_same_marker_classification(&retained, &original, &single);
        }
        for key in [
            "op_id",
            "origin_fence",
            "allocation_id",
            "runtime_generation",
            "request_digest",
        ] {
            let mut missing = original.clone();
            missing.remove(key);
            assert_matches_other(&original, &missing);
            assert_matches_other(&missing, &original);
            let mut malformed = original.clone();
            malformed.insert(key, mongodb::bson::Bson::Boolean(true));
            assert_matches_other(&original, &malformed);
            assert_matches_other(&malformed, &original);
        }
        for (key, replacement) in [
            ("single_post", mongodb::bson::Bson::Boolean(false)),
            ("single_post", mongodb::bson::Bson::String("true".into())),
            ("origin_fence", mongodb::bson::Bson::Int32(17)),
            (
                "request_digest",
                mongodb::bson::Bson::String("other".into()),
            ),
            ("unrecognized", mongodb::bson::Bson::Null),
        ] {
            let mut changed = single.clone();
            changed.insert(key, replacement);
            assert_same_marker_classification(&changed, &original, &single);
        }
    }

    fn assert_matches_other(expected: &Document, retained: &Document) {
        assert!(matches!(
            observed_cold_home_marker(expected, retained),
            ColdHomeMarker::Other
        ));
    }

    fn assert_same_marker_classification(
        retained: &Document,
        original: &Document,
        single: &Document,
    ) {
        let selection = observed_cold_home_marker(original, retained);
        assert_eq!(
            matches!(selection, ColdHomeMarker::Legacy),
            retained == original
        );
        assert_eq!(
            matches!(selection, ColdHomeMarker::SingleSend),
            retained == single
        );
    }
}

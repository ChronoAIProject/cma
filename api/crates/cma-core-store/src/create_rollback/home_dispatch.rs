//! Only the worker that creates the dispatch marker can issue the original POST.

use super::create_allocation_dispatch::cold_allocation_dispatch;
use super::home_dispatch_rules::{
    self, home_answer_accepted, home_answer_write, home_expiry_window, home_marker,
    home_marker_is_sent, home_replay_step, home_request_is_own, home_send_window,
    late_answer_fence, original_send_retained, unanswered_home, HomeAnswer, HomeAnswerCustody,
    HomeAnswerWrite, HomeAttachments, HomeReplayStep, LateAnswerParent, SentHomeRequest,
};
use crate::agent_access_requests::worker_rules::exactly_one_match;
use crate::guarded::TransitionOutcome;
use crate::work_schema::numbered_phase::operation_phase_filter;
use crate::CoreStore;
use cma_kit_mongo::signed;
use cma_operation_runner::fenced_timeout::OperationContext;
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::{SandboxHome, SandboxStoreError};
use layer3_adapter::{HomeProvisionReceipt, HomeVolumeRequest, HomeVolumeScope};
use mongodb::bson::{self, doc, serialize_to_document, Bson, Document};
use mongodb::options::ReadConcern;

/// Stored marker of the Home request.
pub const HOME_DISPATCH: &str = "op_create_home_dispatch";
/// Stored marker of the worker that sent the single request.
pub const HOME_SINGLE_SEND_ORIGIN: &str = "op_create_home_single_send_origin";
/// Stored answer of the provider.
pub const HOME_ACK: &str = "op_create_home_ack";

/// What the caller may do with the Home request of its Create.
pub type HomeDispatch = home_dispatch_rules::HomeDispatch<Box<HomeProvisionReceipt>>;

// formal: no decision — Add the fixed tag of a Home request that is sent once.
pub fn single_home_dispatch(mut marker: Document) -> Document {
    marker.insert("single_post", true);
    marker
}

// formal: blocked — Compare the stored marker with both historical forms of the same request. | BSON | Decided by create_rollback::home_dispatch_rules::home_marker and create_rollback::home_dispatch_rules::home_marker_is_sent. | cold_receiver::a_rollback_reads_both_forms_of_its_home_marker
pub fn home_dispatch_matches(marker: &Document, plain: &Document) -> bool {
    home_marker_is_sent(home_marker(
        Some(marker),
        plain,
        &single_home_dispatch(plain.clone()),
        |stored, form| stored == form,
    ))
}

// formal: blocked — Bind the Home request of the same Sandbox to the qualified allocation marker. | BSON and the provider's request digest | Decided by create_rollback::home_dispatch_rules::home_request_is_own and create_rollback::create_allocation_dispatch::rules::cold_dispatch_identity. | cold_receiver::a_rollback_reads_both_forms_of_its_home_marker
pub fn cold_home_dispatch(
    ctx: &OperationContext,
    request: &HomeVolumeRequest,
) -> Result<Document, SandboxStoreError> {
    if !home_request_is_own(&request.sandbox_id, ctx.sandbox_id.as_str()) {
        return Err(SandboxStoreError::Conflict);
    }
    let mut marker = cold_allocation_dispatch(ctx)?;
    marker.insert("request_digest", request.computed_sha256());
    Ok(marker)
}

impl CoreStore {
    /// Record the one send of this Home request, or classify an earlier send.
    // formal: blocked — Insert the marker once and read the durable marker after a refusal. | MongoDB driver, BSON and the provider's request type | Decided by create_rollback::home_dispatch_rules::home_send_window and agent_access_requests::worker_rules::exactly_one_match. | home_dispatch::a_home_request_is_sent_only_before_the_deadline
    pub async fn dispatch_cold_home(
        &self,
        ctx: &OperationContext,
        request: &HomeVolumeRequest,
    ) -> Result<Option<HomeDispatch>, SandboxStoreError> {
        let Some(before_deadline) = home_send_window(ctx.lease.phase) else {
            return Err(SandboxStoreError::Conflict);
        };
        let plain = cold_home_dispatch(ctx, request)?;
        let single = single_home_dispatch(plain.clone());
        let encoded = serialize_to_document(request)
            .map_err(|e| SandboxStoreError::Corrupt(e.to_string()))?;
        let authority = operation_phase_filter("provisioning", ctx, OpExecPhase::Executing, true)?;
        let current = doc! {"$and":[authority, {"$expr":{"$and":[
            {before_deadline:[{"$toLong":"$$NOW"},"$op_lease.deadline_at_ms"]},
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
        let recorded = self
            .sandboxes()
            .update_one(
                first,
                doc! {"$set":{HOME_DISPATCH:&single, HOME_SINGLE_SEND_ORIGIN:&single}},
            )
            .await
            .map_err(unavailable)?;
        if exactly_one_match(recorded.matched_count) {
            return Ok(Some(HomeDispatch::First));
        }
        // A lost write acknowledgement returns above. A later invocation must
        // classify the durable marker before it is allowed into the provider.
        let row = self
            .sandboxes()
            .find_one(current)
            .projection(doc! {HOME_DISPATCH:1,HOME_ACK:1})
            .read_concern(ReadConcern::majority())
            .await
            .map_err(unavailable)?;
        row.map(|row| replay_dispatch(&row, &plain, ctx, request))
            .transpose()
    }

    /// Whether the one Home request is still unanswered after the deadline.
    // formal: blocked — Read the held rollback whose request has no answer. | MongoDB driver, BSON and the provider's request type | Decided by create_rollback::home_dispatch_rules::home_expiry_window. | home_dispatch::a_home_request_is_sent_only_before_the_deadline
    pub async fn expired_unbound_home(
        &self,
        ctx: &OperationContext,
        request: &HomeVolumeRequest,
    ) -> Result<bool, SandboxStoreError> {
        let Some(from_deadline) =
            home_expiry_window(ctx.lease.op_kind, request.policy.is_native_vct())
        else {
            return Ok(false);
        };
        let marker = single_home_dispatch(cold_home_dispatch(ctx, request)?);
        let authority =
            operation_phase_filter("provisioning", ctx, OpExecPhase::FencingRollback, true)?;
        let pending = doc! {
            HOME_DISPATCH: &marker, HOME_SINGLE_SEND_ORIGIN: &marker,
            HOME_ACK: {"$exists":false}, "op_create_provider_posts":{"$exists":false},
            "record.runtime":Bson::Null,
            "record.lifecycle.home.receipt":Bson::Null,
            "$expr":{from_deadline:[{"$toLong":"$$NOW"}, "$op_lease.deadline_at_ms"]},
        };
        Ok(self
            .sandboxes()
            .find_one(doc! {"$and":[authority,pending]})
            .projection(doc! {"_id":1})
            .read_concern(ReadConcern::majority())
            .await
            .map_err(unavailable)?
            .is_some())
    }

    /// A superseded worker may contribute evidence, but cannot publish its old Home.
    // formal: blocked — Record the first answer under the custody that sent the request. | MongoDB driver, BSON and the provider's receipt type | Decided by create_rollback::home_dispatch_rules::home_answer_accepted, create_rollback::home_dispatch_rules::late_answer_fence, agent_access_requests::worker_rules::exactly_one_match and create_rollback::home_dispatch_rules::home_answer_write. | home_dispatch::an_answer_needs_its_original_request
    pub async fn retain_home_ack(
        &self,
        ctx: &OperationContext,
        owner: &str,
        ack: &HomeProvisionReceipt,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        let marker = single_home_dispatch(cold_home_dispatch(ctx, &ack.home().request)?);
        let fence = signed(ctx.lease.originating_fence(), "origin_fence")
            .map_err(SandboxStoreError::Corrupt)?;
        // A fenced Create may still receive its sole POST reply after rollback.
        // It must match the bound UID, or the original unbound request.
        if !home_answer_accepted(
            HomeAnswerCustody::Returned {
                requested_sandbox: &ack.home().request.sandbox_id,
                sandbox: ctx.sandbox_id.as_str(),
            },
            provider_answer(ack),
            sent_request(ctx, &ack.home().request),
            |answered, sent| answered == sent,
            |sent, answered| sent == answered,
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        let request = serialize_to_document(&ack.home().request)
            .map_err(|e| SandboxStoreError::Corrupt(e.to_string()))?;
        let bound = serialize_to_document(&ack.home().receipt)
            .map_err(|e| SandboxStoreError::Corrupt(e.to_string()))?;
        let failed_fence = late_answer_fence(LateAnswerParent::Failed);
        let retiring_fence = late_answer_fence(LateAnswerParent::Retiring);
        let custody = doc! {"_id":ctx.sandbox_id.as_str(),"owner":owner, HOME_DISPATCH:&marker,
        "$or":[{"status":"provisioning","op_lease.op_id": &ctx.lease.op_id}, {
            "status":"failed", "record.status":"failed", "op_lease.op_kind":"provision_sandbox",
            "op_lease.op_id":&ctx.lease.op_id, "op_lease.phase":"fencing_rollback",
            HOME_SINGLE_SEND_ORIGIN:&marker, "record.lifecycle.home.request":request,
            "record.lifecycle.home.receipt":{"$in":[bound, Bson::Null]},
            "record.lifecycle.home.native_pool":Bson::Null,
            "record.lifecycle.home.released":{"$ne":true},
            "$expr":{"$and":[
                {"$eq":["$op_terminal_result.op_fence","$op_lease.op_fence"]},
                {failed_fence:[{"$ifNull":["$op_lease.admitted_fence","$op_lease.op_fence"]},fence]}
            ]}
        }, {
            "status":"retiring","op_lease.op_kind":"retire_sandbox",
            "$expr":{retiring_fence:[{"$ifNull":["$op_lease.admitted_fence","$op_lease.op_fence"]},fence]}
        }]};
        let ack =
            serialize_to_document(ack).map_err(|e| SandboxStoreError::Corrupt(e.to_string()))?;
        let guard =
            doc! {"$and":[&custody, {"$or":[{HOME_ACK:{"$exists":false}},{HOME_ACK:&ack}]}]};
        let written = self
            .sandboxes()
            .update_one(guard, doc! {"$set":{HOME_ACK:ack}})
            .await
            .map_err(unavailable)?;
        let written = exactly_one_match(written.matched_count);
        let custody_exists = !written
            && self
                .sandboxes()
                .find_one(custody)
                .projection(doc! {"_id":1})
                .read_concern(ReadConcern::majority())
                .await
                .map_err(unavailable)?
                .is_some();
        match home_answer_write(written, custody_exists) {
            HomeAnswerWrite::Applied => Ok(TransitionOutcome::Applied),
            HomeAnswerWrite::Conflict => Err(SandboxStoreError::Conflict),
            HomeAnswerWrite::Superseded => Ok(TransitionOutcome::Superseded),
        }
    }
}

/// Compute follows the majority-acknowledged Home bind. A late POST receipt may
/// survive the lost executing lease, but cannot by itself advance that bind.
// formal: blocked — Observe the stored Home and its markers. | BSON, Serde and the provider's request type | Decided by create_rollback::home_dispatch_rules::unanswered_home and create_rollback::home_dispatch_rules::original_send_retained. | home_dispatch::an_unbound_home_keeps_its_original_sender
pub fn unbound_original(
    row: &Document,
    ctx: &OperationContext,
) -> Result<Option<HomeDispatch>, SandboxStoreError> {
    let home = unanswered_home(row.get(HOME_SINGLE_SEND_ORIGIN), || {
        let raw = row
            .get_document("record")
            .and_then(|r| r.get_document("lifecycle"))
            .and_then(|l| l.get_document("home"))
            .map_err(|_| SandboxStoreError::Conflict)?;
        let home: SandboxHome = bson::deserialize_from_document(raw.clone())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        Ok::<_, SandboxStoreError>((home_attachments(&home), home))
    })?;
    let Some(home) = home else {
        return Ok(None);
    };
    let plain = cold_home_dispatch(ctx, &home.request)?;
    if !original_send_retained(
        row.get_document(HOME_DISPATCH).ok(),
        row.get_document(HOME_SINGLE_SEND_ORIGIN).ok(),
        &single_home_dispatch(plain.clone()),
        |stored, single| stored == single,
    ) {
        return Ok(None);
    }
    replay_dispatch(row, &plain, ctx, &home.request).map(Some)
}

// formal: no decision — Record the presence of each attachment and the kind of volume.
fn home_attachments(home: &SandboxHome) -> HomeAttachments {
    HomeAttachments {
        released: home.released,
        has_receipt: home.receipt.is_some(),
        has_native_pool: home.native_pool.is_some(),
        native_volume: home.request.policy.is_native_vct(),
    }
}

// formal: no decision — Borrow the operands of the provider's answer unchanged.
fn provider_answer(
    ack: &HomeProvisionReceipt,
) -> HomeAnswer<'_, &HomeVolumeRequest, &HomeVolumeScope> {
    HomeAnswer {
        is_valid: ack.validate().is_ok(),
        operation_id: ack.operation_id(),
        request: &ack.home().request,
        has_native_authority: ack.home().receipt.native_authority.is_some(),
        provider_scope: ack.provider_scope(),
    }
}

// formal: no decision — Borrow the operands of the request that this Create sent.
fn sent_request<'a>(
    ctx: &'a OperationContext,
    request: &'a HomeVolumeRequest,
) -> SentHomeRequest<'a, &'a HomeVolumeRequest, &'a HomeVolumeScope> {
    SentHomeRequest {
        operation_id: &ctx.lease.op_id,
        request,
        scope: request.scope.as_ref(),
    }
}

/// Classify the durable marker of an earlier send.
// formal: blocked — Compare the stored marker and decode the recorded answer. | BSON, Serde and the provider's receipt type | Decided by create_rollback::home_dispatch_rules::home_marker, create_rollback::home_dispatch_rules::home_replay_step and create_rollback::home_dispatch_rules::home_answer_accepted. | home_dispatch::a_later_worker_never_sends_again
pub fn replay_dispatch(
    row: &Document,
    plain: &Document,
    ctx: &OperationContext,
    request: &HomeVolumeRequest,
) -> Result<HomeDispatch, SandboxStoreError> {
    let marker = home_marker(
        row.get_document(HOME_DISPATCH).ok(),
        plain,
        &single_home_dispatch(plain.clone()),
        |stored, form| stored == form,
    );
    let answer = match home_replay_step(marker, row.get(HOME_ACK)) {
        HomeReplayStep::Refuse => return Err(SandboxStoreError::Conflict),
        HomeReplayStep::Observe => return Ok(HomeDispatch::Observe),
        HomeReplayStep::ReadAnswer(answer) => answer,
    };
    let ack: HomeProvisionReceipt = bson::deserialize_from_document(
        answer
            .as_document()
            .ok_or(SandboxStoreError::Conflict)?
            .clone(),
    )
    .map_err(|e| SandboxStoreError::Corrupt(e.to_string()))?;
    if !home_answer_accepted(
        HomeAnswerCustody::Recorded(marker),
        provider_answer(&ack),
        sent_request(ctx, request),
        |answered, sent| answered == sent,
        |sent, answered| sent == answered,
    ) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(HomeDispatch::Accepted(Box::new(ack)))
}

// formal: no decision — Keep the driver's error text.
fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

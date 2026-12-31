//! Serialize provider send authorization and rollback on the exact Create row.
use std::{sync::Arc, time::Duration};

use cma_operation_runner::fenced_timeout::{OperationContext, OperationResource};
use layer2_core::sandbox::{lifecycle::ActiveOpLease, store::SandboxStoreError};
use layer3_adapter::create_allocation::{
    AllocationDispatchJournal, AllocationObject, AllocationPost, AllocationResource,
    AllocationRollbackJournal, AllocationSend, CreateAllocation, CreateAllocationRollback,
    RecordedAllocationPost,
};
use layer3_adapter::{agent_sandbox::NativePoolCleanup, AdapterError, Result};
use mongodb::bson::{self, doc, Document};
use mongodb::{
    options::{Acknowledgment, ReadConcern, WriteConcern},
    Collection,
};
use serde::Deserialize;

use crate::{work_schema::numbered_phase, CoreStore};

pub mod rules;

#[cfg(test)]
mod authority_tests;

use rules::{
    allocation_identity_matches, allocation_marker_forms, checkpoint_write, claim_cleanup_update,
    cold_dispatch_identity, fenced_post_custody_matches, fenced_post_phase_is_open,
    fenced_post_runtime, journaled_marker, provider_journal_record_matches, provider_journal_slot,
    provider_live_authority, provider_post_identity_matches, provider_post_read,
    provider_post_replay, provider_receipt_authority, provider_receipt_matches,
    provider_receipt_update, provider_receipt_write, provider_send_update, send_acknowledgement,
    send_phase_is_open, AllocationIdentity, AllocationMarker, CheckpointPost, CheckpointWrite,
    ColdDispatch, ColdDispatchContext, ColdDispatchRefusal, FencedPostCustody, JournalSlot,
    ProviderPostIdentity, ProviderPostRead, ProviderPostReplay, ProviderReceiptObservation,
    ProviderReceiptWrite, ProviderSendObservation, ReceiptEquality, SendAcknowledgement,
};

struct MongoAllocationDispatch {
    sandboxes: Collection<Document>,
    context: OperationContext,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecordedPost {
    post: AllocationPost,
    object: Option<AllocationObject>,
    claim_cleanup: Option<NativePoolCleanup>,
    #[serde(default)]
    refused: bool,
}

impl CoreStore {
    // formal: core — Bind the admitted allocation and original context to the Sandbox collection. | BSON collection and journal trait object | create_identity applies this rule for admission. | create_rollback::create_allocation_dispatch::rules::cold_dispatch_identity
    pub fn create_allocation_journal(
        &self,
        context: &OperationContext,
    ) -> Result<(CreateAllocation, Arc<dyn AllocationRollbackJournal>)> {
        let allocation = create_identity(context)?;
        let journal = Arc::new(MongoAllocationDispatch {
            sandboxes: self.sandboxes(),
            context: context.clone(),
        });
        Ok((allocation, journal))
    }
}

impl MongoAllocationDispatch {
    // formal: core — Render the live numbered filter and bind it to the original journaled dispatch. | BSON | The rule selects the current phase and live requirement. The phase filter renders the exact lease guards. | create_rollback::create_allocation_dispatch::rules::provider_live_authority
    fn authority(&self) -> Result<Document> {
        let context = &self.context;
        let dispatch = cold_dispatch_parts(context).map_err(|_| invalid())?;
        let authority = provider_live_authority(context.lease.phase, dispatch);
        let marker = render_marker(authority.marker);
        Ok(doc! {"$and": [
            numbered_phase::sandbox_phase_filter(
                authority.status,
                &numbered_phase::SandboxPhaseContext {
                    is_sandbox: matches!(&context.resource, OperationResource::Sandbox),
                    sandbox_id: &context.sandbox_id,
                    lease: &context.lease,
                    owner_epoch: context.owner_epoch,
                    runtime_generation: context.runtime_generation,
                    attempt: context.attempt,
                    quiescence_target: &context.quiescence_target,
                },
                authority.phase,
                authority.require_live_lease,
            ).map_err(|_| invalid())?,
            {"$expr": {"$eq": [authority.marker_path, {"$literal": marker}]}},
        ]})
    }

    /// A POST authorized before R1 may return after takeover. Persist its
    /// outcome against the original dispatch without granting new send authority.
    // formal: core — Render the returning POST selector with its original dispatch and operation. | BSON | The rule supplies the exact ordered equalities without live-lease fields. | create_rollback::create_allocation_dispatch::rules::provider_receipt_authority
    fn receipt_authority(&self) -> Result<Document> {
        let dispatch = cold_dispatch_parts(&self.context).map_err(|_| invalid())?;
        let authority = provider_receipt_authority(dispatch);
        Ok(doc! {
            authority.sandbox_path: authority.sandbox_id,
            "$and": Vec::from(authority.terms.map(render_receipt_equality)),
        })
    }

    // formal: blocked — Read the selected resource on the numbered lease and check its decoded record. | MongoDB driver and Serde | Decided by create_rollback::create_allocation_dispatch::rules::provider_post_read, create_rollback::create_allocation_dispatch::rules::provider_journal_slot and create_rollback::create_allocation_dispatch::rules::provider_journal_record_matches. | create_allocation_dispatch::provider_post_read_preserves_the_runtime_guard
    async fn read_resource(
        &self,
        kind: AllocationResource,
        expected_runtime: Option<&Option<layer3_adapter::RuntimeHandle>>,
    ) -> Result<Option<RecordedPost>> {
        let read = provider_post_read(
            matches!(kind, AllocationResource::Claim),
            expected_runtime.map(|runtime| runtime.as_ref().map(|handle| handle.as_str())),
        );
        let mut authority = self.authority()?;
        render_runtime_filter(&mut authority, &read);
        let row = self
            .sandboxes
            .find_one(authority)
            .projection(doc! {read.projection: read.include_field})
            .read_concern(ReadConcern::linearizable())
            .max_time(Duration::from_secs(read.max_seconds))
            .await
            .map_err(unavailable)?;
        self.read_record(&read, row.as_ref())
    }

    // formal: core — Decode the selected POST and return the original record only under its exact identity. | BSON and Serde | provider_journal_slot distinguishes absent slots from malformed evidence first. | create_rollback::create_allocation_dispatch::rules::provider_journal_record_matches
    fn read_record(
        &self,
        read: &ProviderPostRead<'_>,
        row: Option<&Document>,
    ) -> Result<Option<RecordedPost>> {
        let Some(row) = row else {
            return Ok(None);
        };
        let Some(posts) = decode_journal_slot(row.get(read.post_root))? else {
            return Ok(None);
        };
        let Some(record) = decode_journal_slot(posts.get(read.entry))? else {
            return Ok(None);
        };
        let record: RecordedPost =
            bson::deserialize_from_document(record.clone()).map_err(|_| invalid())?;
        let expected = cold_dispatch_parts(&self.context).map_err(|_| invalid())?;
        if !provider_journal_record_matches(
            &dispatch_identity(&expected),
            &allocation_identity(&record.post.allocation),
            read.claim,
            matches!(record.post.resource, AllocationResource::Claim),
            record.refused,
            record.object.as_ref(),
        ) {
            return Err(invalid());
        }
        Ok(Some(record))
    }

    // formal: blocked — Run the qualified receipt write and read back the original only when needed. | MongoDB driver and BSON | Decided by create_rollback::create_allocation_dispatch::rules::provider_receipt_update, create_rollback::create_allocation_dispatch::rules::provider_receipt_write and create_rollback::create_allocation_dispatch::rules::provider_receipt_matches. | create_allocation_dispatch::provider_receipt_replay_uses_original_observation
    async fn write_receipt(
        &self,
        post: &AllocationPost,
        observed: Option<&AllocationObject>,
    ) -> Result<()> {
        self.validate_post(post)?;
        let (authority, update) = self.receipt_update(post, observed)?;
        let write = self
            .sandboxes
            .update_one(authority, update)
            .write_concern(majority())
            .await
            .map_err(unavailable)?;
        let expected_uid = observed.map(|object| object.uid.as_str());
        match provider_receipt_write(write.modified_count, expected_uid) {
            ProviderReceiptWrite::Applied => Ok(()),
            ProviderReceiptWrite::ReadExisting { expected_uid } => {
                let record = self.read(post).await?;
                let stored = record.as_ref().map(|record| ProviderReceiptObservation {
                    refused: record.refused,
                    object: record.object.as_ref().map(|object| object.uid.as_str()),
                });
                if provider_receipt_matches(expected_uid, stored) {
                    Ok(())
                } else {
                    Err(invalid())
                }
            }
        }
    }

    // formal: core — Render the exact returning POST and both absent outcome fields, then serialize the selected outcome. | BSON and Serde | The rule binds the original POST and chooses the two ordered outcome fields. | create_rollback::create_allocation_dispatch::rules::provider_receipt_update
    fn receipt_update(
        &self,
        post: &AllocationPost,
        observed: Option<&AllocationObject>,
    ) -> Result<(Document, Document)> {
        let mut authority = self.receipt_authority()?;
        let plan = provider_receipt_update(
            matches!(post.resource, AllocationResource::Claim),
            post,
            observed,
        );
        authority.insert(
            "$expr",
            doc! {"$eq": [plan.post_path, {"$literal":
                bson::serialize_to_document(plan.post).map_err(|_| invalid())?,
            }]},
        );
        authority.insert(plan.other_outcome, doc! {"$exists": false});
        authority.insert(plan.target, doc! {"$exists": false});
        let outcome = match plan.observed {
            Some(object) => {
                bson::Bson::Document(bson::serialize_to_document(object).map_err(|_| invalid())?)
            }
            None => bson::Bson::Boolean(true),
        };
        Ok((authority, doc! {"$set": {plan.target: outcome}}))
    }

    // formal: core — Require the admitted allocation before validating the provider scope. | Wire validation error | Compare the original five allocation fields and pass the original scope to the Wire validator. | create_rollback::create_allocation_dispatch::rules::allocation_identity_matches
    fn validate_post(&self, post: &AllocationPost) -> Result<()> {
        let dispatch = cold_dispatch_parts(&self.context).map_err(|_| invalid())?;
        if !allocation_identity_matches(
            &dispatch_identity(&dispatch),
            &allocation_identity(&post.allocation),
        ) {
            return Err(invalid());
        }
        post.scope.validate().map_err(Into::into)
    }

    // formal: blocked — Return the original read result only for the exact requested POST. | MongoDB driver and BSON record | Decided by create_rollback::create_allocation_dispatch::rules::provider_post_identity_matches. | create_allocation_dispatch::provider_post_replay_requires_the_whole_request
    async fn read(&self, post: &AllocationPost) -> Result<Option<RecordedPost>> {
        let recorded = self.read_resource(post.resource, None).await?;
        match_recorded_post(post, recorded)
    }
}

impl MongoAllocationDispatch {
    // formal: core — Apply the validated provider send and its read-back. | MongoDB driver and Serde | send_phase_is_open, provider_send_update and send_acknowledgement select the guard, update and result before the replay. | create_rollback::create_allocation_dispatch::rules::provider_post_replay
    async fn send_post(&self, post: &AllocationPost) -> Result<AllocationSend> {
        if !send_phase_is_open(self.context.lease.phase) {
            return Ok(AllocationSend::Closed);
        }
        self.validate_post(post)?;
        let (authority, update) = render_send_update(self.authority()?, post)?;
        let staged = self
            .sandboxes
            .update_one(authority, update)
            .write_concern(majority())
            .await
            .map_err(unavailable)?;
        match send_acknowledgement(staged.modified_count, staged.matched_count) {
            SendAcknowledgement::Send => Ok(AllocationSend::Send),
            SendAcknowledgement::RenewLease => Err(AdapterError::Unavailable(
                "Create dispatch requires a renewed lease".into(),
            )),
            SendAcknowledgement::ReadExistingPost => {
                let stored = self
                    .read(post)
                    .await?
                    .map(|record| ProviderSendObservation {
                        refused: record.refused,
                        object: record.object,
                    });
                Ok(match provider_post_replay(stored) {
                    ProviderPostReplay::Closed => AllocationSend::Closed,
                    ProviderPostReplay::Refused => AllocationSend::Refused,
                    ProviderPostReplay::Observe { object } => AllocationSend::Observe(object),
                })
            }
        }
    }

    // formal: core — Recover the original POST under exact numbered rollback custody. | MongoDB driver, BSON and derived operation key | fenced_post_phase_is_open and fenced_post_runtime guard the same read. | create_rollback::create_allocation_dispatch::rules::fenced_post_custody_matches
    async fn recorded_post(
        &self,
        rollback: &CreateAllocationRollback,
        resource: AllocationResource,
    ) -> Result<Option<RecordedAllocationPost>> {
        if !fenced_post_phase_is_open(self.context.lease.phase) {
            return Ok(None);
        }
        let dispatch = cold_dispatch_parts(&self.context).map_err(|_| invalid())?;
        let current = FencedPostCustody {
            allocation: dispatch_identity(&dispatch),
            owner_member: &self.context.lease.owner_member,
            owner_epoch: self.context.owner_epoch,
            write_fence: self.context.lease.op_fence,
        };
        let requested = FencedPostCustody {
            allocation: allocation_identity(&rollback.allocation),
            owner_member: &rollback.owner_member,
            owner_epoch: rollback.owner_epoch,
            write_fence: rollback.write_fence,
        };
        if !fenced_post_custody_matches(&current, &requested) {
            return Ok(None);
        }
        let action_key = self.context.quiescence_key();
        let Some(original_runtime) = fenced_post_runtime(
            action_key.as_str(),
            &rollback.action_key,
            &rollback.original_runtime,
        ) else {
            return Ok(None);
        };
        Ok(self
            .read_resource(resource, Some(original_runtime))
            .await?
            .map(|record| RecordedAllocationPost {
                post: record.post,
                object: record.object,
                claim_cleanup: record.claim_cleanup,
                refused: record.refused,
            }))
    }
}

#[async_trait::async_trait]
impl AllocationDispatchJournal for MongoAllocationDispatch {
    // formal: blocked — Forward the original POST to the guarded send. | async trait | No choice here. Decided by create_rollback::create_allocation_dispatch::rules::provider_post_replay. | create_allocation_dispatch::the_journal_port_forwards_each_post_unchanged
    async fn begin_post(&self, post: &AllocationPost) -> Result<AllocationSend> {
        self.send_post(post).await
    }

    // formal: blocked — Send the original submitted object into the shared receipt writer. | async trait | No choice here. Decided by create_rollback::create_allocation_dispatch::rules::provider_receipt_update and create_rollback::create_allocation_dispatch::rules::provider_receipt_matches. | create_allocation_dispatch::the_journal_port_forwards_each_post_unchanged
    async fn observe_post(&self, post: &AllocationPost, object: &AllocationObject) -> Result<()> {
        self.write_receipt(post, Some(object)).await
    }

    // formal: blocked — Send a refusal into the shared receipt writer. | async trait | No choice here. Decided by create_rollback::create_allocation_dispatch::rules::provider_receipt_update and create_rollback::create_allocation_dispatch::rules::provider_receipt_matches. | create_allocation_dispatch::the_journal_port_forwards_each_post_unchanged
    async fn refuse_post(&self, post: &AllocationPost) -> Result<()> {
        self.write_receipt(post, None).await
    }
}

#[async_trait::async_trait]
impl AllocationRollbackJournal for MongoAllocationDispatch {
    // formal: blocked — Forward the rollback and resource to the custody read. | async trait | No choice here. Decided by create_rollback::create_allocation_dispatch::rules::fenced_post_custody_matches. | create_allocation_dispatch::the_journal_port_forwards_each_post_unchanged
    async fn fenced_post(
        &self,
        rollback: &CreateAllocationRollback,
        resource: AllocationResource,
    ) -> Result<Option<RecordedAllocationPost>> {
        self.recorded_post(rollback, resource).await
    }

    // formal: blocked — Validate the cleanup, read the recorded POST and write under it. | async trait, MongoDB driver and Layer 3 cleanup type without a verified export | Decided by cma_sandbox_contract::native_authority::cleanup_decision, create_rollback::create_allocation_dispatch::rules::checkpoint_write, create_rollback::create_allocation_dispatch::rules::claim_cleanup_update and worktrees::rules::cas_matched_one. | create_allocation_dispatch::a_cleanup_is_validated_before_its_post_is_read
    async fn checkpoint_claim_cleanup(
        &self,
        rollback: &CreateAllocationRollback,
        post: &RecordedAllocationPost,
        cleanup: &NativePoolCleanup,
    ) -> Result<bool> {
        cleanup.validate()?;
        let observed = self
            .fenced_post(rollback, AllocationResource::Claim)
            .await?;
        let observed = observed
            .as_ref()
            .map(|record| (checkpoint_post(record), &record.claim_cleanup));
        let object = match checkpoint_write(
            &checkpoint_post(post),
            observed,
            &post.claim_cleanup,
            |found, prior| found == prior,
            post.object
                .as_ref()
                .map(|object| (object, object.uid.as_str())),
            cleanup.claim.as_ref().map(|claim| claim.uid.as_str()),
        ) {
            CheckpointWrite::Superseded => return Ok(false),
            CheckpointWrite::Invalid => return Err(invalid()),
            CheckpointWrite::Write(object) => object,
        };
        let (authority, update) = render_claim_cleanup_update(
            self.authority()?,
            &post.post,
            object,
            &post.claim_cleanup,
            cleanup,
        )?;
        let result = self
            .sandboxes
            .update_one(authority, update)
            .write_concern(majority())
            .await
            .map_err(unavailable)?;
        Ok(crate::worktrees::rules::cas_matched_one(
            result.matched_count,
        ))
    }
}

// formal: blocked — Borrow the complete original POST, optional object and refusal for the checkpoint. | Layer 3 provider types | No choice here. Decided by create_rollback::create_allocation_dispatch::rules::checkpoint_write. | create_allocation_dispatch::a_cleanup_is_validated_before_its_post_is_read
fn checkpoint_post(record: &RecordedAllocationPost) -> CheckpointPost<'_> {
    CheckpointPost {
        post: post_identity(&record.post),
        object: record
            .object
            .as_ref()
            .map(|object| (object.uid.as_str(), object.resource_version.as_str())),
        refused: record.refused,
    }
}

// formal: core — Render the exact stored POST, object and previous cleanup receipt and its replacement. | BSON and Serde | The rule binds every path and borrowed input. | create_rollback::create_allocation_dispatch::rules::claim_cleanup_update
fn render_claim_cleanup_update<P: serde::Serialize, O: serde::Serialize, C: serde::Serialize>(
    mut authority: Document,
    post: &P,
    object: &O,
    previous: &Option<C>,
    replacement: &C,
) -> Result<(Document, Document)> {
    let update = claim_cleanup_update(post, object, previous, replacement);
    authority.insert(
        "$expr",
        doc! {"$and": [
            {"$eq": [update.post_path, {"$literal":
                bson::serialize_to_document(update.post).map_err(|_| invalid())?,
            }]},
            {"$eq": [update.object_path, {"$literal":
                bson::serialize_to_document(update.object).map_err(|_| invalid())?,
            }]},
            {"$eq": [{"$ifNull": [update.cleanup_path, null]}, {"$literal":
                bson::serialize_to_bson(update.previous).map_err(|_| invalid())?,
            }]},
        ]},
    );
    Ok((
        authority,
        doc! {"$set": {update.replacement_field:
            bson::serialize_to_document(update.replacement).map_err(|_| invalid())?,
        }},
    ))
}

// formal: core — Serialize the selected send slot and its server-time guards. | BSON and Serde | The rule supplies the exact slot, time comparison and original POST. | create_rollback::create_allocation_dispatch::rules::provider_send_update
fn render_send_update(
    mut authority: Document,
    post: &AllocationPost,
) -> Result<(Document, Vec<Document>)> {
    let plan = provider_send_update(
        matches!(post.resource, AllocationResource::Claim),
        post,
        ActiveOpLease::RENEWAL_INTERVAL.as_millis() as i64,
    );
    authority.insert(plan.slot, doc! {"$exists": false});
    authority.insert(
        "$expr",
        doc! {"$and": [
            {plan.strict_before: [{"$toLong": plan.server_time}, plan.deadline_path]},
            {"$in": [{"$type": plan.journal_path}, [plan.missing_type, plan.object_type]]},
        ]},
    );
    // Keep the one send right untouched when there is less than a renewal tick.
    let ready = doc! {plan.strict_before: [
        {"$add": [{"$toLong": plan.server_time}, plan.renewal_tick_ms]},
        {"$min": [plan.lease_expiry_path, plan.deadline_path]},
    ]};
    let entry = doc! {plan.entry: {
        "post": bson::serialize_to_document(plan.post).map_err(|_| invalid())?,
    }};
    let update = doc! {"$set": {
        plan.journal_field: {"$cond": [
            ready,
            {"$mergeObjects": [plan.journal_path, {"$literal": entry}]},
            plan.journal_path,
        ]}
    }};
    Ok((authority, vec![update]))
}

// formal: core — Forward the original decoded result after comparing the complete POST. | Adapter record | The rule accepts absence and otherwise compares all request fields. | create_rollback::create_allocation_dispatch::rules::provider_post_identity_matches
fn match_recorded_post(
    post: &AllocationPost,
    recorded: Option<RecordedPost>,
) -> Result<Option<RecordedPost>> {
    let observed = recorded.as_ref().map(|record| post_identity(&record.post));
    if !provider_post_identity_matches(&post_identity(post), observed) {
        return Err(invalid());
    }
    Ok(recorded)
}

// formal: blocked — Encode the optional runtime guard from the original read plan. | BSON Document builder | Decided by create_rollback::create_allocation_dispatch::rules::provider_post_read. | create_allocation_dispatch::provider_post_read_preserves_the_runtime_guard
fn render_runtime_filter(authority: &mut Document, read: &ProviderPostRead<'_>) {
    if let Some(guard) = &read.runtime {
        authority.insert(
            "$expr",
            doc! {"$eq": [
                {"$ifNull": [guard.path, null]},
                {"$literal": guard.expected},
            ]},
        );
    }
}

// formal: core — Distinguish missing, malformed and present journal BSON. | BSON value | The rule selects absence, refusal or the original document. | create_rollback::create_allocation_dispatch::rules::provider_journal_slot
fn decode_journal_slot(value: Option<&bson::Bson>) -> Result<Option<&Document>> {
    let slot = match value {
        None => JournalSlot::Missing,
        Some(bson::Bson::Document(document)) => JournalSlot::Document(document),
        Some(_) => JournalSlot::NonDocument,
    };
    provider_journal_slot(slot).map_err(|_| invalid())
}

// formal: no decision — Borrow the five fields of the admitted allocation.
fn dispatch_identity<'a>(dispatch: &ColdDispatch<'a>) -> AllocationIdentity<'a> {
    AllocationIdentity {
        sandbox_id: dispatch.sandbox_id,
        allocation_id: dispatch.allocation_id,
        operation_id: dispatch.operation_id,
        originating_fence: dispatch.originating_fence,
        runtime_generation: dispatch.runtime_generation,
    }
}

// formal: no decision — Borrow the five fields of the stored allocation.
fn allocation_identity(allocation: &CreateAllocation) -> AllocationIdentity<'_> {
    AllocationIdentity {
        sandbox_id: &allocation.sandbox_id,
        allocation_id: &allocation.allocation_id,
        operation_id: &allocation.operation_id,
        originating_fence: allocation.originating_fence,
        runtime_generation: allocation.runtime_generation,
    }
}

// formal: blocked — Borrow the entire immutable POST and name its resource. | Layer 3 provider types | Decided by create_rollback::create_allocation_dispatch::rules::provider_post_identity_matches from this view. | create_allocation_dispatch::the_journal_port_forwards_each_post_unchanged
fn post_identity(post: &AllocationPost) -> ProviderPostIdentity<'_> {
    ProviderPostIdentity {
        allocation: allocation_identity(&post.allocation),
        scope: post.scope.as_str(),
        namespace: &post.namespace,
        is_claim: matches!(post.resource, AllocationResource::Claim),
        name: &post.name,
        request_digest: &post.request_digest,
    }
}

// formal: blocked — Encode each supplied receipt comparison in its specified BSON shape. | BSON Document builder | Decided by create_rollback::create_allocation_dispatch::rules::provider_receipt_authority. | create_allocation_dispatch::receipt_authority_keeps_the_original_sandbox_and_operation
fn render_receipt_equality(term: ReceiptEquality<'_>) -> Document {
    let (path, operand) = match term {
        ReceiptEquality::Status { path, value } => (path, bson::Bson::from(value)),
        ReceiptEquality::Marker { path, marker } => (
            path,
            bson::Bson::Document(doc! { "$literal": render_marker(marker) }),
        ),
        ReceiptEquality::Operation { path, id } => {
            (path, bson::Bson::Document(doc! { "$literal": id }))
        }
    };
    doc! { "$expr": { "$eq": [path, operand] } }
}

// formal: core — Convert the qualified identity into the original owned provider fields. | legacy allocation record | The rule qualifies the original allocation before the conversion. | create_rollback::create_allocation_dispatch::rules::cold_dispatch_identity
fn create_identity(context: &OperationContext) -> Result<CreateAllocation> {
    let dispatch = cold_dispatch_parts(context).map_err(|_| invalid())?;
    Ok(CreateAllocation {
        sandbox_id: dispatch.sandbox_id.into(),
        allocation_id: dispatch.allocation_id.into(),
        operation_id: dispatch.operation_id.into(),
        originating_fence: dispatch.originating_fence,
        runtime_generation: dispatch.runtime_generation,
    })
}

// formal: no decision — Construct the existing missing-authority error.
fn invalid() -> AdapterError {
    AdapterError::Rejected("Create provider dispatch has no matching durable authority".into())
}

// formal: no decision — Map driver errors uniformly to the existing availability error.
fn unavailable(_: mongodb::error::Error) -> AdapterError {
    AdapterError::Unavailable("Create provider dispatch authority is unavailable".into())
}

// formal: no decision — Build the original fixed majority write concern.
fn majority() -> WriteConcern {
    WriteConcern::builder().w(Acknowledgment::Majority).build()
}

// formal: core — Encode the qualified original cold Sandbox marker. | BSON | The rule binds the marker fields and their signed widths. | create_rollback::create_allocation_dispatch::rules::cold_dispatch_identity
pub fn cold_allocation_dispatch(
    ctx: &OperationContext,
) -> std::result::Result<Document, SandboxStoreError> {
    Ok(render_marker(AllocationMarker {
        dispatch: cold_dispatch_parts(ctx)?,
        version: None,
    }))
}

// formal: core — Borrow the original context and translate the qualified refusal. | Runner context and BSON error type | The rule selects the exact identity or refusal. | create_rollback::create_allocation_dispatch::rules::cold_dispatch_identity
fn cold_dispatch_parts(
    ctx: &OperationContext,
) -> std::result::Result<ColdDispatch<'_>, SandboxStoreError> {
    cold_dispatch(ctx).map_err(refused_dispatch)
}

/// The dispatch that the original operation names, or why it is no cold Create.
// formal: core — Hand the resource and the target of the operation to the rule as they are. | create_rollback::create_allocation_dispatch::rules::cold_dispatch_identity
pub(crate) fn cold_dispatch(
    ctx: &OperationContext,
) -> std::result::Result<ColdDispatch<'_>, ColdDispatchRefusal> {
    cold_dispatch_identity(ColdDispatchContext {
        sandbox_id: ctx.sandbox_id.as_str(),
        operation_id: &ctx.lease.op_id,
        originating_fence: ctx.lease.originating_fence(),
        write_fence: ctx.lease.op_fence,
        runtime_generation: ctx.runtime_generation,
        kind: ctx.lease.op_kind,
        resource: &ctx.resource,
        target: &ctx.quiescence_target,
    })
}

/// The store error of each refusal.
// formal: blocked — Name the refusal of the rule as a store error. | Layer 2 store errors | Decided by create_rollback::create_allocation_dispatch::rules::cold_dispatch_identity. Each refusal keeps its own error. | cold_allocation::a_damaged_create_is_no_foreign_one
pub(crate) fn refused_dispatch(refusal: ColdDispatchRefusal) -> SandboxStoreError {
    match refusal {
        ColdDispatchRefusal::Invalid => {
            SandboxStoreError::InvalidTransaction("invalid cold allocation dispatch")
        }
        ColdDispatchRefusal::OriginFence => {
            SandboxStoreError::Corrupt("origin_fence exceeds the BSON integer range".into())
        }
        ColdDispatchRefusal::RuntimeGeneration => {
            SandboxStoreError::Corrupt("runtime_generation exceeds the BSON integer range".into())
        }
    }
}

// formal: no decision — Encode each supplied field unchanged in the stored allocation marker.
pub fn allocation_marker(
    op_id: &str,
    origin_fence: i64,
    allocation_id: &str,
    generation: i64,
) -> Document {
    doc! {"op_id":op_id, "origin_fence":origin_fence, "allocation_id":allocation_id, "runtime_generation":generation}
}

// formal: core — Encode the qualified original marker with its historical provider POST version. | BSON | cold_dispatch_identity supplies the marker fields. | create_rollback::create_allocation_dispatch::rules::journaled_marker
pub fn journaled_cold_allocation_dispatch(
    ctx: &OperationContext,
) -> std::result::Result<Document, SandboxStoreError> {
    Ok(render_marker(journaled_marker(cold_dispatch_parts(ctx)?)))
}

// formal: core — Encode both qualified forms in their checked order. | BSON | cold_dispatch_identity supplies the marker fields. | create_rollback::create_allocation_dispatch::rules::allocation_marker_forms
pub fn cold_allocation_dispatch_forms(
    ctx: &OperationContext,
) -> std::result::Result<[Document; 2], SandboxStoreError> {
    Ok(allocation_marker_forms(cold_dispatch_parts(ctx)?).map(render_marker))
}

// formal: blocked — Render the original signed fields and the supplied optional BSON version tag. | BSON Document builder | Decided by create_rollback::create_allocation_dispatch::rules::cold_dispatch_identity and create_rollback::create_allocation_dispatch::rules::allocation_marker_forms. | create_allocation_dispatch::create_dispatch_markers_retain_origin_and_bson_width
pub(crate) fn render_marker(marker: AllocationMarker<'_>) -> Document {
    let dispatch = marker.dispatch;
    let mut document = allocation_marker(
        dispatch.operation_id,
        dispatch.bson_origin_fence,
        dispatch.allocation_id,
        dispatch.bson_runtime_generation,
    );
    if let Some(version) = marker.version {
        document.insert(version.field, version.value);
    }
    document
}

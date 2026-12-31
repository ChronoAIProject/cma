//! Admit an image update from a Paused or an Active Sandbox.
//!
//! A Paused Sandbox starts with a Revive of its original image. The request
//! waits on the row and continues when that Revive has published.

use super::image_update_admission::{self, ImageAdmissionWrite};
use super::image_update_followup::stored_owner_epoch;
use super::image_update_permits::{reset_permits, ImageUpdateTarget};
use super::image_update_request_rules::{
    active_update_admitted, admission_fence, carries_home_recovery, direct_or_followup,
    evidence_write, followup_continues, home_is_kept, intent_write, kept_request_step,
    open_followup, original_runtime_admitted, owner_epoch_is_current, paused_update_admitted,
    row_epoch, stored_intent_admitted, target_generation, ActiveRequest, ContinuedRequest,
    EvidenceWrite, IntentWrite, KeptHome, KeptRequest, KeptRequestStep, ObservedSandbox,
    OriginalRuntime, PausedRequest, PublishedRevive, UpdateNames,
};
use super::recovery_pause::{ANCHOR_DISPATCH, TARGET_DISPATCH};
use super::{conflict, corrupt, ApplyError};
use crate::agent_log_segments::transaction_scope::TransactionScope;
use crate::guarded::{check_fence, lifecycle_admission_filter, transition_with_fence_where};
use crate::CoreStore;
use cma_kit_mongo::signed;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{RuntimeBinding, Sandbox, SandboxEventKind, SandboxStatus};
use mongodb::bson::{
    deserialize_from_bson, doc, serialize_to_bson, serialize_to_document, Bson, Document,
};
use mongodb::ClientSession;
use serde::{Deserialize, Serialize};

const INTENT: &str = "op_image_update_intent";

/// The request to update a Paused Sandbox.
#[derive(Clone, Copy)]
pub struct PausedImageUpdate<'a> {
    pub request_id: &'a str,
    pub first_leg_id: &'a str,
    pub target_image: &'a str,
    pub owner_member: &'a str,
    pub owner_epoch: u64,
    pub admitted_at_ms: i64,
    pub at: &'a str,
    pub evidence: Option<&'a Sandbox>,
}

/// The accepted request that waits for the Revive of the original image.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ImageUpdateIntent {
    pub request_id: String,
    pub target_image: String,
    pub original_image: String,
    pub first_leg_id: String,
    pub first_leg_fence: i64,
}

/// The request to update an Active Sandbox.
#[derive(Clone, Copy)]
pub struct ActiveImageUpdate<'a> {
    pub request_id: &'a str,
    pub operation_id: &'a str,
    pub target_image: &'a str,
    pub owner_member: &'a str,
    pub owner_epoch: u64,
    pub admitted_at_ms: i64,
    pub at: &'a str,
}

type Admitting<'a, T> = BoxFuture<'a, Result<T, ApplyError>>;

/// What the caller's store does for a Paused Sandbox.
pub struct PausedUpdateCalls<'a, S> {
    pub store: &'a S,
    pub immutable_image: fn(&str) -> bool,
    pub stored_version: fn(&Sandbox) -> i64,
    /// Admit the Revive of the original image.
    pub admit_revive: for<'b> fn(
        &'b S,
        &'b mut ClientSession,
        &'b Sandbox,
        PausedImageUpdate<'b>,
    ) -> Admitting<'b, (Sandbox, ActiveOpLease)>,
}

/// What the caller's store does for an Active Sandbox.
pub struct ActiveUpdateCalls<'a, S> {
    pub store: &'a S,
    pub immutable_image: fn(&str) -> bool,
    pub decode: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    pub encode: fn(&Sandbox) -> Result<Document, SandboxStoreError>,
    /// Refuse a Sandbox with open work and fence its participants.
    pub fence_idle:
        for<'b> fn(&'b S, &'b Sandbox, &'b str, &'b mut ClientSession) -> Admitting<'b, ()>,
    /// Meter the written successor of this revision.
    pub record_saved:
        for<'b> fn(&'b S, &'b mut ClientSession, &'b Sandbox, u64) -> Admitting<'b, ()>,
    pub append_event: for<'b> fn(
        &'b S,
        &'b mut ClientSession,
        &'b Sandbox,
        SandboxEventKind,
    ) -> Admitting<'b, ()>,
}

/// The recorded target and the Revive that it waited for.
pub struct OpenFollowup<'a> {
    pub target_image: &'a str,
    pub revive: &'a ActiveOpLease,
}

/// The stored request with the operation that continues it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowupRequest {
    pub request_id: String,
    pub operation_id: String,
    pub at: String,
}

impl CoreStore {
    /// Admit the original image through Op 7. Only the qualified target and
    /// parent request are retained for the separate Active-to-Rotating CAS.
    // formal: blocked — Check the request, let the caller admit the Revive, then store the request on that row. | MongoDB driver and BSON | Decided by sandbox_transactions::image_update_request_rules::paused_update_admitted and sandbox_transactions::image_update_request_rules::intent_write. | image_update_request::a_refused_request_reaches_no_store
    pub async fn stage_paused_image_update<S: Sync>(
        &self,
        session: &mut ClientSession,
        current: &Sandbox,
        request: PausedImageUpdate<'_>,
        calls: PausedUpdateCalls<'_, S>,
    ) -> Result<(Sandbox, ActiveOpLease, ImageUpdateIntent), ApplyError> {
        let original = current
            .retained_runtime_binding()
            .map(|runtime| runtime.runtime_version.as_str());
        let admitted = paused_update_admitted(
            current.status,
            PausedRequest {
                request_id: request.request_id,
                first_leg_id: request.first_leg_id,
                target_image: request.target_image,
            },
            original,
            calls.immutable_image,
        );
        let original = original.filter(|_| admitted).ok_or_else(conflict)?;
        let (mut next, lease) =
            (calls.admit_revive)(calls.store, session, current, request).await?;
        debug_assert_eq!(lease.op_kind, MajorOpKind::ReviveSandbox);
        let intent = ImageUpdateIntent {
            request_id: request.request_id.into(),
            target_image: request.target_image.into(),
            original_image: original.into(),
            first_leg_id: lease.op_id.clone(),
            first_leg_fence: signed(lease.originating_fence(), "image update revive fence")
                .map_err(corrupt)?,
        };
        let encoded = serialize_to_document(&intent).map_err(corrupt)?;
        let predicate = revived_row(current, next.revision, &lease, request)?;
        let mut mutation = doc! {"$set": {INTENT: encoded}};
        if let Some(evidence) = request.evidence {
            copy_maintenance_evidence(&mut next, evidence);
            mutation = with_evidence(mutation, &next, (calls.stored_version)(&next))?;
            next.validate().map_err(corrupt)?;
        }
        let outcome = transition_with_fence_where(
            &self.sandboxes(),
            session,
            current.id.as_str(),
            lease.op_fence,
            "reviving",
            predicate,
            mutation,
        )
        .await?;
        match intent_write(outcome) {
            IntentWrite::Stored => Ok((next, lease, intent)),
            IntentWrite::Conflict => Err(conflict()),
            IntentWrite::Busy => Err(image_update_admission::superseded(SandboxStatus::Reviving)),
        }
    }

    /// The caller fences the qualified release before passing the captured
    /// Active row. This write shares the session with participant fencing.
    // formal: blocked — Read the row, check it with the request, fence the participants, then write the Rotating successor with its usage and event. | MongoDB driver and BSON | Decided by sandbox_transactions::image_update_request_rules::owner_epoch_is_current and sandbox_transactions::image_update_request_rules::target_generation. | image_update_request::an_unread_sandbox_is_not_updated
    pub async fn stage_active_image_update<S: Sync>(
        &self,
        session: &mut ClientSession,
        expected: &Sandbox,
        request: ActiveImageUpdate<'_>,
        evidence: Option<&Sandbox>,
        calls: ActiveUpdateCalls<'_, S>,
    ) -> Result<(Sandbox, ActiveOpLease, ImageUpdateTarget), ApplyError> {
        let row = self
            .sandboxes()
            .find_one(doc! {"_id": expected.id.as_str(), "owner": expected.owner.as_str()})
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
        let current = (calls.decode)(&row).map_err(ApplyError::Domain)?;
        if !request_fits_sandbox(&current, expected, request, calls.immutable_image) {
            return Err(conflict());
        }
        // Credential delivery can acquire a grant without changing the
        // aggregate revision. Read its custody in the parent write transaction.
        self.sandboxes()
            .find_one(idle_credential(&current))
            .projection(doc! {"_id": 1})
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .ok_or_else(conflict)?;
        let epoch = signed(request.owner_epoch, "image update owner epoch").map_err(corrupt)?;
        if !owner_epoch_is_current(stored_owner_epoch(&row), request.owner_epoch) {
            return Err(conflict());
        }
        let receiver_epoch =
            image_update_admission::receiver_epoch(&row, &current, request.owner_member, epoch)?;
        let original = original_runtime(&current, request.target_image, calls.immutable_image)
            .ok_or_else(conflict)?;
        if !request_continues(&row, &current, original, request, calls.immutable_image)? {
            return Err(conflict());
        }
        let claim = kept_claim(&current).ok_or_else(conflict)?;
        let generation = target_generation(
            current.lifecycle.runtime_generation_high_water,
            original.provision_generation,
        )
        .ok_or_else(conflict)?;
        let lease = ActiveOpLease::successor(
            current.operation_lease(),
            request.operation_id.into(),
            MajorOpKind::UpdateSandboxImage,
            request.owner_member.into(),
            request.admitted_at_ms,
        )
        .ok_or_else(conflict)?;
        let target = ImageUpdateTarget {
            request_id: request.request_id.into(),
            operation_id: lease.op_id.clone(),
            origin_fence: lease.originating_fence(),
            target_image: request.target_image.into(),
            original: original.clone(),
            generation,
        };
        (calls.fence_idle)(calls.store, &current, request.at, session).await?;
        let next = rotating_successor(&current, &lease, &target, request.at, evidence)?;
        let mut fields = (calls.encode)(&next).map_err(ApplyError::Domain)?;
        fields.remove("pending_followup_update");
        fields.extend(admitted_fields(&current, &target, receiver_epoch, claim)?);
        self.stage_active_image_admission(
            session,
            ImageAdmissionWrite {
                current: &current,
                row: &row,
                lease: &lease,
                epoch,
                fields,
                reset: cleared_fields(),
            },
            |id, fence, status, predicate| {
                lifecycle_admission_filter(id, fence, status, predicate).map_err(ApplyError::from)
            },
            |collection, session, id, fence| async move {
                let check = check_fence(&collection, session, id, fence).await?;
                Ok(admission_fence(check))
            },
        )
        .await?;
        (calls.record_saved)(calls.store, session, &next, current.revision).await?;
        let changed = SandboxEventKind::StatusChanged {
            from: current.status,
            to: next.status,
        };
        (calls.append_event)(calls.store, session, &next, changed).await?;
        Ok((next, lease, target))
    }

    /// Read the request that continues after the Revive of this Sandbox.
    // formal: blocked — Read the one row of an open update in the running transaction and take its request. | MongoDB driver | No choice here. A Sandbox without an open update reads nothing, an absent row is a conflict. | image_update_request::a_followup_takes_the_stored_request
    pub async fn read_image_followup<'a>(
        &self,
        scope: &mut TransactionScope<'_>,
        expected: &'a Sandbox,
        admitted_at_ms: i64,
        immutable: fn(&str) -> bool,
    ) -> Result<Option<(OpenFollowup<'a>, FollowupRequest)>, ApplyError> {
        let Some(followup) = open_image_followup(expected)? else {
            return Ok(None);
        };
        let row = scope
            .find_one(&self.sandboxes(), followup_row(expected, &followup))
            .await
            .map_err(ApplyError::Driver)?
            .ok_or_else(conflict)?;
        let request = followup_request(&row, expected, &followup, admitted_at_ms, immutable)?;
        Ok(Some((followup, request)))
    }
}

/// The recorded target of an Active Sandbox, or nothing when it has none.
// formal: blocked — Compare the state of the Sandbox and hand out the target with its Revive. | Layer 2 Sandbox aggregate | Decided by sandbox_transactions::image_update_request_rules::open_followup. | image_update_request::a_recorded_target_continues_after_its_revive
pub fn open_image_followup(expected: &Sandbox) -> Result<Option<OpenFollowup<'_>>, ApplyError> {
    let revive = expected.operation_lease();
    let target = open_followup(
        expected.status,
        expected.pending_followup_update(),
        revive.map(|lease| lease.op_kind),
    )
    .map_err(|()| conflict())?;
    Ok(target
        .zip(revive)
        .map(|(target_image, revive)| OpenFollowup {
            target_image,
            revive,
        }))
}

/// The Active row that still waits for this target after this Revive.
// formal: blocked — Name the row, its Revive and its recorded target. | BSON | No choice here. | image_update_request::each_read_names_the_expected_row
pub fn followup_row(expected: &Sandbox, followup: &OpenFollowup<'_>) -> Document {
    doc! {
        "_id": expected.id.as_str(),
        "owner": expected.owner.as_str(),
        "status": "active",
        "op_lease.op_id": &followup.revive.op_id,
        "pending_followup_update": followup.target_image,
    }
}

/// Take the stored request of this row and derive the operation that continues it.
// formal: blocked — Read the stored request, derive its operation and format the time. | BSON and the derived key library | No choice here. A row without a request is a conflict. | image_update_request::a_followup_takes_the_stored_request
pub fn followup_request(
    row: &Document,
    expected: &Sandbox,
    followup: &OpenFollowup<'_>,
    admitted_at_ms: i64,
    immutable: fn(&str) -> bool,
) -> Result<FollowupRequest, ApplyError> {
    let intent = read_image_update_intent(row, immutable)?.ok_or_else(conflict)?;
    Ok(FollowupRequest {
        request_id: intent.request_id,
        operation_id: followup_operation_id(expected, followup.revive),
        at: rfc3339_from_millis(admitted_at_ms)?,
    })
}

/// Read the accepted request of this row.
// formal: blocked — Decode the stored request and check its names. | BSON and Serde | Decided by sandbox_transactions::image_update_request_rules::stored_intent_admitted. | image_update_request::a_stored_request_needs_its_revive
pub fn read_image_update_intent(
    row: &Document,
    immutable: fn(&str) -> bool,
) -> Result<Option<ImageUpdateIntent>, ApplyError> {
    let Some(value) = row.get(INTENT) else {
        return Ok(None);
    };
    let intent: ImageUpdateIntent = deserialize_from_bson(value.clone()).map_err(corrupt)?;
    if !stored_intent_admitted(intent_names(&intent), intent.first_leg_fence, immutable) {
        return Err(corrupt("invalid admitted image update intent"));
    }
    Ok(Some(intent))
}

/// The time of the admission as stored text.
// formal: blocked — Convert the milliseconds. A time before 1970 or out of range is a conflict. | std::time::SystemTime | No choice here. | image_update_request::a_followup_takes_the_stored_request
pub fn rfc3339_from_millis(now_ms: i64) -> Result<String, ApplyError> {
    let duration = u64::try_from(now_ms)
        .ok()
        .map(std::time::Duration::from_millis)
        .ok_or_else(conflict)?;
    std::time::SystemTime::UNIX_EPOCH
        .checked_add(duration)
        .map(layer2_core::rfc3339_at)
        .ok_or_else(conflict)
}

// formal: no decision — Borrow the names of the stored request unchanged.
fn intent_names(intent: &ImageUpdateIntent) -> UpdateNames<'_> {
    UpdateNames {
        request_id: &intent.request_id,
        first_leg_id: &intent.first_leg_id,
        original_image: &intent.original_image,
        target_image: &intent.target_image,
    }
}

// formal: blocked — Derive the key from the Revive. | Derived key library | No choice here. | image_update_request::a_followup_takes_the_stored_request
fn followup_operation_id(sandbox: &Sandbox, first: &ActiveOpLease) -> String {
    first
        .effect_keys(sandbox.id.as_str())
        .supervisor_operation_key("update.admit_followup")
        .to_string()
}

/// The row that the admitted Revive left, still leased and before both deadlines.
// formal: blocked — Name the row, its target and every condition of the write. | BSON | Decided by sandbox_transactions::image_update_request_rules::row_epoch. | image_update_request::a_request_without_an_epoch_needs_a_row_without_one
pub fn revived_row(
    current: &Sandbox,
    revision: u64,
    lease: &ActiveOpLease,
    request: PausedImageUpdate<'_>,
) -> Result<Document, ApplyError> {
    let epoch = signed(request.owner_epoch, "image update owner epoch").map_err(corrupt)?;
    let epoch = match row_epoch(epoch) {
        None => doc! {"$in": [{"$type": "$owner_epoch"}, ["missing", "null"]]},
        Some(epoch) => doc! {"$eq": ["$owner_epoch", epoch]},
    };
    let exact_lease = serialize_to_bson(lease).map_err(corrupt)?;
    Ok(doc! {
        "owner": current.owner.as_str(),
        "revision": signed(revision, "image update revive revision").map_err(corrupt)?,
        "pending_followup_update": request.target_image,
        "$expr": {"$and": [
            epoch,
            {"$eq": ["$op_lease", {"$literal": exact_lease}]},
            {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.lease_until_ms"]},
            {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]},
        ]},
    })
}

/// Take over what the maintenance recorded about this update.
// formal: blocked — Copy the recorded fields. | Layer 2 Sandbox aggregate | Decided by sandbox_transactions::image_update_request_rules::carries_home_recovery. | image_update_request::only_a_rotating_sandbox_takes_the_recovery
pub fn copy_maintenance_evidence(next: &mut Sandbox, evidence: &Sandbox) {
    let (to, from) = (&mut next.lifecycle, &evidence.lifecycle);
    to.runtime_update.clone_from(&from.runtime_update);
    to.runtime_migration_admission
        .clone_from(&from.runtime_migration_admission);
    to.custom_runtime.clone_from(&from.custom_runtime);
    if carries_home_recovery(next.status) {
        to.home_recovery.clone_from(&from.home_recovery);
    }
}

/// An absent field stays absent, exactly as the aggregate serializes it: the
/// envelope reader treats a present key as migration state.
// formal: blocked — Encode the lifecycle and store or remove each recorded field. | BSON and Serde | Decided by sandbox_transactions::image_update_request_rules::evidence_write. | image_update_request::an_absent_field_is_removed
pub fn with_evidence(
    mut mutation: Document,
    next: &Sandbox,
    stored_version: i64,
) -> Result<Document, ApplyError> {
    let mut lifecycle = serialize_to_document(&next.lifecycle).map_err(corrupt)?;
    let mut stored = doc! {"document_schema_version": stored_version};
    let mut absent = Document::new();
    for field in [
        "runtime_update",
        "runtime_migration_admission",
        "custom_runtime",
    ] {
        let path = format!("record.lifecycle.{field}");
        match evidence_write(lifecycle.remove(field)) {
            EvidenceWrite::Store(value) => stored.insert(path, value),
            EvidenceWrite::Remove => absent.insert(path, ""),
        };
    }
    mutation
        .get_document_mut("$set")
        .map_err(corrupt)?
        .extend(stored);
    if !absent.is_empty() {
        mutation.insert("$unset", absent);
    }
    Ok(mutation)
}

// formal: blocked — Borrow the row and the request as they are. | Layer 2 Sandbox aggregate | Decided by sandbox_transactions::image_update_request_rules::active_update_admitted. | image_update_request::only_an_unchanged_active_sandbox_is_updated
pub fn request_fits_sandbox(
    current: &Sandbox,
    expected: &Sandbox,
    request: ActiveImageUpdate<'_>,
    immutable: fn(&str) -> bool,
) -> bool {
    active_update_admitted(
        &ObservedSandbox {
            sandbox: current,
            status: current.status,
            operation: current.in_flight_operation(),
            pending_credential: current.credential.pending.as_ref(),
        },
        expected,
        ActiveRequest {
            request_id: request.request_id,
            operation_id: request.operation_id,
            target_image: request.target_image,
            owner_member: request.owner_member,
            owner_epoch: request.owner_epoch,
            admitted_at_ms: request.admitted_at_ms,
        },
        |current, expected| current == expected,
        immutable,
    )
}

/// The Sandbox without a running credential delivery or a channel cleanup.
// formal: blocked — Name the row and the two kinds of open custody. | BSON | No choice here. The filter holds the comparison. | image_update_request::each_read_names_the_expected_row
pub fn idle_credential(current: &Sandbox) -> Document {
    doc! {
        "_id": current.id.as_str(),
        "channel_reuse_cleanup_execution": {"$exists": false},
        "$expr": {"$or": [
            {"$in": [{"$type": "$credential_maintenance"}, ["missing", "null"]]},
            {"$and": [
                {"$in": [{"$type": "$credential_maintenance.lease_until_ms"}, ["int", "long"]]},
                {"$lte": ["$credential_maintenance.lease_until_ms", {"$toLong": "$$NOW"}]},
            ]},
        ]},
    }
}

// formal: blocked — Borrow the runtime of the Sandbox. | Layer 2 Sandbox aggregate | Decided by sandbox_transactions::image_update_request_rules::original_runtime_admitted. | image_update_request::the_replaced_runtime_is_booted_and_numbered
pub fn original_runtime<'a>(
    current: &'a Sandbox,
    target_image: &str,
    immutable: fn(&str) -> bool,
) -> Option<&'a RuntimeBinding> {
    let runtime = current.runtime.as_ref();
    let observed = runtime.map(|runtime| OriginalRuntime {
        runtime_id: &runtime.runtime_id,
        boot_id: runtime.boot_id.as_deref(),
        generation: runtime.provision_generation,
        image: &runtime.runtime_version,
    });
    runtime.filter(|_| original_runtime_admitted(observed, target_image, immutable))
}

/// A Sandbox with a recorded target is updated only by its stored request.
// formal: blocked — Name the recorded target of the Sandbox and read the stored request only for it. | Layer 2 Sandbox aggregate | Decided by sandbox_transactions::image_update_request_rules::direct_or_followup. | image_update_request::a_request_continues_only_as_itself
pub fn request_continues(
    row: &Document,
    current: &Sandbox,
    original: &RuntimeBinding,
    request: ActiveImageUpdate<'_>,
    immutable: fn(&str) -> bool,
) -> Result<bool, ApplyError> {
    direct_or_followup(current.pending_followup_update(), |recorded_target| {
        stored_request_continues(row, current, original, request, recorded_target, immutable)
    })
}

// formal: blocked — Read the stored request and the published Revive, then compare them with this request. | BSON and the derived key library | Decided by sandbox_transactions::image_update_request_rules::followup_continues. | image_update_request::a_request_continues_only_as_itself
fn stored_request_continues(
    row: &Document,
    current: &Sandbox,
    original: &RuntimeBinding,
    request: ActiveImageUpdate<'_>,
    recorded_target: &str,
    immutable: fn(&str) -> bool,
) -> Result<bool, ApplyError> {
    let intent = read_image_update_intent(row, immutable)?.ok_or_else(conflict)?;
    let first = current.operation_lease().ok_or_else(conflict)?;
    let result = row.get_document("op_terminal_result");
    followup_continues(
        intent_names(&intent),
        intent.first_leg_fence,
        PublishedRevive {
            kind: first.op_kind,
            operation_id: &first.op_id,
            fence: signed(first.op_fence, "image update revive write fence").map_err(corrupt)?,
            committed_phase: row.get_str("op_committed_phase").ok(),
            result_fence: result.and_then(|result| result.get_i64("op_fence")).ok(),
        },
        ContinuedRequest {
            recorded_target,
            request_id: request.request_id,
            operation_id: request.operation_id,
            target_image: request.target_image,
            derived_operation_id: &followup_operation_id(current, first),
            running_image: &original.runtime_version,
        },
        || signed(first.originating_fence(), "image update revive fence").map_err(corrupt),
    )
}

/// The provider object of the Home that the update keeps.
// formal: blocked — Borrow the Home and its claim, then name the object and its version. | Layer 2 Home and BSON | Decided by sandbox_transactions::image_update_request_rules::home_is_kept. | image_update_request::an_update_needs_its_home
pub fn kept_claim(current: &Sandbox) -> Option<Document> {
    let home = current.lifecycle.home.as_deref();
    let claim = home.and_then(|home| home.retained_native_claim());
    let kept = home_is_kept(home.map(|home| KeptHome {
        released: home.released,
        receipt: home.receipt.as_ref(),
        claim_uid: claim.map(|claim| claim.uid.as_str()),
        claim_version: claim.map(|claim| claim.resource_version.as_str()),
    }));
    claim
        .filter(|_| kept)
        .map(|claim| doc! {"uid": &claim.uid, "resource_version": &claim.resource_version})
}

/// The Rotating Sandbox that keeps its original image for a return.
// formal: blocked — Move the aggregate, take over the evidence and record the start of the kept request. | Layer 2 Sandbox aggregate | Decided by sandbox_transactions::image_update_request_rules::kept_request_step. | image_update_request::a_continued_update_starts_its_request
pub fn rotating_successor(
    current: &Sandbox,
    lease: &ActiveOpLease,
    target: &ImageUpdateTarget,
    at: &str,
    evidence: Option<&Sandbox>,
) -> Result<Sandbox, ApplyError> {
    let mut next = current.clone();
    next.transition(SandboxStatus::Rotating, at.into(), None)
        .map_err(|_| conflict())?;
    next.hydrate_operation_lease(Some(lease.clone()));
    next.hydrate_pending_followup_update(None)
        .map_err(|_| conflict())?;
    next.lifecycle.runtime_generation_high_water = target.generation;
    next.lifecycle.rollback_image = Some(target.original.runtime_version.clone());
    if let Some(evidence) = evidence {
        copy_maintenance_evidence(&mut next, evidence);
    }
    let mut kept = next
        .lifecycle
        .runtime_update
        .as_mut()
        .and_then(|state| state.request.as_mut());
    let step = kept_request_step(
        current.pending_followup_update(),
        &target.target_image,
        kept.as_deref().map(|kept| KeptRequest {
            target_version: &kept.target_version,
            completed_at: kept.completed_at.as_deref(),
            failed_at: kept.failed_at.as_deref(),
            failure: kept.failure.as_ref(),
        }),
    );
    match (step, kept.as_mut()) {
        (KeptRequestStep::Refuse, _) => return Err(conflict()),
        (KeptRequestStep::Start, Some(kept)) => kept.started_at = Some(at.into()),
        _ => {}
    }
    next.validate().map_err(corrupt)?;
    Ok(next)
}

/// The fields of the row beside the aggregate.
// formal: blocked — Encode the target and the provider object. | BSON and Serde | No choice here. | image_update_request::an_admission_writes_its_own_fields
pub fn admitted_fields(
    current: &Sandbox,
    target: &ImageUpdateTarget,
    receiver_epoch: i64,
    claim: Document,
) -> Result<Document, ApplyError> {
    let original = &target.original.runtime_version;
    Ok(doc! {
        "shard_id": i32::from(layer2_core::sandbox_shard_id(current.id.as_str())),
        "owner_epoch": receiver_epoch,
        "runtime_generation": signed(target.generation, "image update generation").map_err(corrupt)?,
        "runtime_image": original,
        "op_attempt": 0_i64,
        "rollback_image": original,
        "op_image_update_target": serialize_to_document(target).map_err(corrupt)?,
        "op_quiescence_target": {
            "kind": "allocation",
            "allocation_id": current.id.as_str(),
            "claim": claim,
            "controller": Bson::Null,
        },
    })
}

/// Every step of an earlier update ends with the admission of a new one.
// formal: blocked — Name the permits and the other steps. | BSON | No choice here. | image_update_request::an_admission_writes_its_own_fields
pub fn cleared_fields() -> Document {
    let mut cleared = reset_permits();
    cleared.extend(doc! {
        "op_retry_at_ms": "",
        "op_rollback_cause": "",
        "op_image_update_rollback": "",
        TARGET_DISPATCH: "",
        ANCHOR_DISPATCH: "",
        "pending_followup_update": "",
    });
    cleared
}

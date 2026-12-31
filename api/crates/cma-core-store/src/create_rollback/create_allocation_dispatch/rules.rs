//! Identity and BSON marker decisions for the original cold Create allocation.

use cma_kit_mongo::integer::signed_value;
use cma_operation_runner::fenced_timeout::{OperationResource, QuiescenceTarget};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ColdDispatchContext<'a> {
    pub sandbox_id: &'a str,
    pub operation_id: &'a str,
    pub originating_fence: u64,
    pub write_fence: u64,
    pub runtime_generation: u64,
    pub kind: MajorOpKind,
    pub resource: &'a OperationResource,
    pub target: &'a QuiescenceTarget,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ColdDispatch<'a> {
    pub sandbox_id: &'a str,
    pub allocation_id: &'a str,
    pub operation_id: &'a str,
    pub originating_fence: u64,
    pub runtime_generation: u64,
    pub bson_origin_fence: i64,
    pub bson_runtime_generation: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ColdDispatchRefusal {
    Invalid,
    OriginFence,
    RuntimeGeneration,
}

/// Rule — Only the Sandbox itself has a cold allocation, and only before that allocation has a claim or a controller.
#[cfg_attr(verus_keep_ghost, verus_spec(allocation => ensures cold_allocation_target_rule(resource, target, allocation)))]
pub fn cold_allocation_target<'a>(
    resource: &OperationResource,
    target: &'a QuiescenceTarget,
) -> Option<&'a str> {
    match (resource, target) {
        (
            OperationResource::Sandbox,
            QuiescenceTarget::Allocation {
                allocation_id,
                claim: None,
                controller: None,
            },
        ) => Some(allocation_id.as_str()),
        _ => None,
    }
}

/// Qualify the original unclaimed cold allocation before checking its two BSON widths.
#[cfg_attr(verus_keep_ghost, verus_spec(qualified => ensures cold_dispatch_identity_rule(&context, qualified)))]
pub fn cold_dispatch_identity(
    context: ColdDispatchContext<'_>,
) -> Result<ColdDispatch<'_>, ColdDispatchRefusal> {
    let allocation_id = cold_allocation_target(context.resource, context.target)
        .ok_or(ColdDispatchRefusal::Invalid)?;
    if !matches!(context.kind, MajorOpKind::ProvisionSandbox)
        || context.operation_id.is_empty()
        || context.originating_fence == 0
        || context.originating_fence > context.write_fence
        || context.runtime_generation == 0
        || !cold_allocation_name_matches(context.sandbox_id.as_bytes(), allocation_id.as_bytes())
    {
        return Err(ColdDispatchRefusal::Invalid);
    }
    let bson_origin_fence =
        signed_value(context.originating_fence).ok_or(ColdDispatchRefusal::OriginFence)?;
    let bson_runtime_generation =
        signed_value(context.runtime_generation).ok_or(ColdDispatchRefusal::RuntimeGeneration)?;
    Ok(ColdDispatch {
        sandbox_id: context.sandbox_id,
        allocation_id,
        operation_id: context.operation_id,
        originating_fence: context.originating_fence,
        runtime_generation: context.runtime_generation,
        bson_origin_fence,
        bson_runtime_generation,
    })
}

/// Rule — A cold allocation name consists of the fixed allocation prefix and the full Sandbox ID.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures cold_allocation_name_result(sandbox@, allocation@, matches)))]
pub fn cold_allocation_name_matches(sandbox: &[u8], allocation: &[u8]) -> bool {
    let allocation_len = allocation.len();
    if allocation_len.checked_sub(4) != Some(sandbox.len())
        || allocation[0] != b's'
        || allocation[1] != b'b'
        || allocation[2] != b'x'
        || allocation[3] != b'-'
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 <= index <= sandbox@.len(),
            allocation_len == allocation@.len(),
            allocation_len as int == sandbox@.len() + 4,
            allocation@[0] == 115 && allocation@[1] == 98
                && allocation@[2] == 120 && allocation@[3] == 45,
            forall|i: int| 0 <= i < index ==> #[trigger] sandbox@[i] == allocation@[i + 4],
        decreases sandbox@.len() - index,
    ))]
    while index < sandbox.len() {
        if sandbox[index] != allocation[index + 4] {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProviderPostVersion {
    pub field: &'static str,
    pub value: i32,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AllocationMarker<'a> {
    pub dispatch: ColdDispatch<'a>,
    pub version: Option<ProviderPostVersion>,
}

/// Add the original provider POST schema tag to the qualified dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(marker => ensures journaled_marker_rule(dispatch, &marker)))]
pub fn journaled_marker(dispatch: ColdDispatch<'_>) -> AllocationMarker<'_> {
    AllocationMarker {
        dispatch,
        version: Some(ProviderPostVersion {
            field: "provider_post_version",
            value: 1,
        }),
    }
}

/// Preserve the historical plain marker followed by its journaled form.
#[cfg_attr(verus_keep_ghost, verus_spec(markers => ensures allocation_marker_forms_rule(dispatch, &markers)))]
pub fn allocation_marker_forms(dispatch: ColdDispatch<'_>) -> [AllocationMarker<'_>; 2] {
    [
        AllocationMarker {
            dispatch,
            version: None,
        },
        journaled_marker(dispatch),
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProviderLiveAuthority<'a> {
    pub phase: OpExecPhase,
    pub status: &'static str,
    pub require_live_lease: bool,
    pub marker_path: &'static str,
    pub marker: AllocationMarker<'a>,
}

/// Require the current numbered phase and the live lease for the original dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(authority => ensures provider_live_authority_rule(phase, dispatch, &authority)))]
pub fn provider_live_authority(
    phase: OpExecPhase,
    dispatch: ColdDispatch<'_>,
) -> ProviderLiveAuthority<'_> {
    ProviderLiveAuthority {
        phase,
        status: "provisioning",
        require_live_lease: true,
        marker_path: "$op_create_allocation_dispatch",
        marker: journaled_marker(dispatch),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProviderReceiptAuthority<'a> {
    pub sandbox_path: &'static str,
    pub sandbox_id: &'a str,
    pub terms: [ReceiptEquality<'a>; 3],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReceiptEquality<'a> {
    Status {
        path: &'static str,
        value: &'static str,
    },
    Marker {
        path: &'static str,
        marker: AllocationMarker<'a>,
    },
    Operation {
        path: &'static str,
        id: &'a str,
    },
}

/// Attach a returning POST to its original Sandbox and dispatch, even after takeover.
#[cfg_attr(verus_keep_ghost, verus_spec(authority => ensures provider_receipt_authority_rule(dispatch, &authority)))]
pub fn provider_receipt_authority(dispatch: ColdDispatch<'_>) -> ProviderReceiptAuthority<'_> {
    ProviderReceiptAuthority {
        sandbox_path: "_id",
        sandbox_id: dispatch.sandbox_id,
        terms: [
            ReceiptEquality::Status {
                path: "$status",
                value: "provisioning",
            },
            ReceiptEquality::Marker {
                path: "$op_create_allocation_dispatch",
                marker: journaled_marker(dispatch),
            },
            ReceiptEquality::Operation {
                path: "$op_lease.op_id",
                id: dispatch.operation_id,
            },
        ],
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AllocationIdentity<'a> {
    pub sandbox_id: &'a str,
    pub allocation_id: &'a str,
    pub operation_id: &'a str,
    pub originating_fence: u64,
    pub runtime_generation: u64,
}

/// Rule — A POST belongs to the admitted allocation only when every identity field agrees.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures allocation_identity_match_rule(expected, actual, matches)))]
pub fn allocation_identity_matches(
    expected: &AllocationIdentity<'_>,
    actual: &AllocationIdentity<'_>,
) -> bool {
    expected.sandbox_id == actual.sandbox_id
        && expected.allocation_id == actual.allocation_id
        && expected.operation_id == actual.operation_id
        && expected.originating_fence == actual.originating_fence
        && expected.runtime_generation == actual.runtime_generation
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProviderPostIdentity<'a> {
    pub allocation: AllocationIdentity<'a>,
    pub scope: &'a str,
    pub namespace: &'a str,
    pub is_claim: bool,
    pub name: &'a str,
    pub request_digest: &'a str,
}

/// An absent record needs no match. A present POST must carry the whole original request.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures provider_post_identity_rule(original, observed, matches)))]
pub fn provider_post_identity_matches(
    original: &ProviderPostIdentity<'_>,
    observed: Option<ProviderPostIdentity<'_>>,
) -> bool {
    let Some(observed) = observed else {
        return true;
    };
    allocation_identity_matches(&original.allocation, &observed.allocation)
        && original.scope == observed.scope
        && original.namespace == observed.namespace
        && original.is_claim == observed.is_claim
        && original.name == observed.name
        && original.request_digest == observed.request_digest
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProviderPostRead<'a> {
    pub claim: bool,
    pub post_root: &'static str,
    pub entry: &'static str,
    pub projection: &'static str,
    pub include_field: i32,
    pub runtime: Option<ProviderRuntimeGuard<'a>>,
    pub max_seconds: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProviderRuntimeGuard<'a> {
    pub path: &'static str,
    pub expected: Option<&'a str>,
}

/// Read only the requested POST and preserve the optional check of the original runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures provider_post_read_rule(claim, expected_runtime, &read)))]
pub fn provider_post_read(
    claim: bool,
    expected_runtime: Option<Option<&str>>,
) -> ProviderPostRead<'_> {
    let (entry, projection) = if claim {
        ("claim", "op_create_provider_posts.claim")
    } else {
        ("sandbox", "op_create_provider_posts.sandbox")
    };
    let runtime = match expected_runtime {
        None => None,
        Some(expected) => Some(ProviderRuntimeGuard {
            path: "$record.runtime.runtime_id",
            expected,
        }),
    };
    ProviderPostRead {
        claim,
        post_root: "op_create_provider_posts",
        entry,
        projection,
        include_field: 1,
        runtime,
        max_seconds: 2,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum JournalSlot<T> {
    Missing,
    NonDocument,
    Document(T),
}

/// Rule — Missing journal evidence is absent, and a present non-document is invalid.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_journal_slot_rule(slot, result)))]
pub fn provider_journal_slot<T>(slot: JournalSlot<T>) -> Result<Option<T>, ()> {
    match slot {
        JournalSlot::Missing => Ok(None),
        JournalSlot::NonDocument => Err(()),
        JournalSlot::Document(document) => Ok(Some(document)),
    }
}

/// Rule — Accept only the same allocation and resource, with mutually exclusive receipt outcomes.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures provider_journal_record_rule(expected, actual, requested_claim, stored_claim, refused, object, accepted)))]
pub fn provider_journal_record_matches<T>(
    expected: &AllocationIdentity<'_>,
    actual: &AllocationIdentity<'_>,
    requested_claim: bool,
    stored_claim: bool,
    refused: bool,
    object: Option<&T>,
) -> bool {
    allocation_identity_matches(expected, actual)
        && requested_claim == stored_claim
        && !(refused && object.is_some())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProviderReceiptUpdate<'a, P, O> {
    pub post_path: &'static str,
    pub post: &'a P,
    pub other_outcome: &'static str,
    pub target: &'static str,
    pub observed: Option<&'a O>,
}

/// Rule — Return a receipt to its exact POST and require both outcome fields to be absent.
#[cfg_attr(verus_keep_ghost, verus_spec(update => ensures provider_receipt_update_rule(claim, post, observed, &update)))]
pub fn provider_receipt_update<'a, P, O>(
    claim: bool,
    post: &'a P,
    observed: Option<&'a O>,
) -> ProviderReceiptUpdate<'a, P, O> {
    let (post_path, object_path, refusal_path) = if claim {
        (
            "$op_create_provider_posts.claim.post",
            "op_create_provider_posts.claim.object",
            "op_create_provider_posts.claim.refused",
        )
    } else {
        (
            "$op_create_provider_posts.sandbox.post",
            "op_create_provider_posts.sandbox.object",
            "op_create_provider_posts.sandbox.refused",
        )
    };
    let (other_outcome, target) = if observed.is_some() {
        (refusal_path, object_path)
    } else {
        (object_path, refusal_path)
    };
    ProviderReceiptUpdate {
        post_path,
        post,
        other_outcome,
        target,
        observed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ProviderReceiptWrite<'a> {
    Applied,
    ReadExisting { expected_uid: Option<&'a str> },
}

/// One modified row confirms the receipt. Otherwise retain the observation for read-back.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures provider_receipt_write_rule(modified, expected_uid, next)))]
pub fn provider_receipt_write(
    modified: u64,
    expected_uid: Option<&str>,
) -> ProviderReceiptWrite<'_> {
    if modified == 1 {
        ProviderReceiptWrite::Applied
    } else {
        ProviderReceiptWrite::ReadExisting { expected_uid }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProviderReceiptObservation<'a> {
    pub refused: bool,
    pub object: Option<&'a str>,
}

/// A retry succeeds only for the recorded refusal or the exact requested object UID.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures provider_receipt_matches_rule(expected_uid, stored, matches)))]
pub fn provider_receipt_matches(
    expected_uid: Option<&str>,
    stored: Option<ProviderReceiptObservation<'_>>,
) -> bool {
    let Some(stored) = stored else {
        return false;
    };
    match expected_uid {
        None => stored.refused,
        Some(uid) => matches!(stored.object, Some(recorded) if recorded == uid),
    }
}

/// Only the executing phase may acquire the original provider send right.
#[cfg_attr(verus_keep_ghost, verus_spec(open => ensures provider_send_phase_rule(phase, open)))]
pub fn send_phase_is_open(phase: OpExecPhase) -> bool {
    matches!(phase, OpExecPhase::Executing)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProviderSendUpdate<'a, P> {
    pub post: &'a P,
    pub slot: &'static str,
    pub entry: &'static str,
    pub journal_field: &'static str,
    pub journal_path: &'static str,
    pub missing_type: &'static str,
    pub object_type: &'static str,
    pub server_time: &'static str,
    pub deadline_path: &'static str,
    pub lease_expiry_path: &'static str,
    pub strict_before: &'static str,
    pub renewal_tick_ms: i64,
}

/// Stage the original POST only in its absent slot with enough live time remaining.
#[cfg_attr(verus_keep_ghost, verus_spec(update => ensures provider_send_update_rule(claim, post, renewal_tick_ms, &update)))]
pub fn provider_send_update<P>(
    claim: bool,
    post: &P,
    renewal_tick_ms: i64,
) -> ProviderSendUpdate<'_, P> {
    let (slot, entry) = if claim {
        ("op_create_provider_posts.claim", "claim")
    } else {
        ("op_create_provider_posts.sandbox", "sandbox")
    };
    ProviderSendUpdate {
        post,
        slot,
        entry,
        journal_field: "op_create_provider_posts",
        journal_path: "$op_create_provider_posts",
        missing_type: "missing",
        object_type: "object",
        server_time: "$$NOW",
        deadline_path: "$op_lease.deadline_at_ms",
        lease_expiry_path: "$op_lease.lease_until_ms",
        strict_before: "$lt",
        renewal_tick_ms,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendAcknowledgement {
    Send,
    RenewLease,
    ReadExistingPost,
}

/// Apply the original precedence of the driver's two observed acknowledgement counts.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures provider_send_ack_rule(modified, matched, next)))]
pub fn send_acknowledgement(modified: u64, matched: u64) -> SendAcknowledgement {
    if modified == 1 {
        SendAcknowledgement::Send
    } else if matched == 1 {
        SendAcknowledgement::RenewLease
    } else {
        SendAcknowledgement::ReadExistingPost
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProviderSendObservation<T> {
    pub refused: bool,
    pub object: Option<T>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ProviderPostReplay<T> {
    Closed,
    Refused,
    Observe { object: Option<T> },
}

/// Preserve the stored refusal or object, or close the send path when no POST is present.
#[cfg_attr(verus_keep_ghost, verus_spec(replay => ensures provider_post_replay_rule(stored, replay)))]
pub fn provider_post_replay<T>(
    stored: Option<ProviderSendObservation<T>>,
) -> ProviderPostReplay<T> {
    match stored {
        None => ProviderPostReplay::Closed,
        Some(ProviderSendObservation { refused: true, .. }) => ProviderPostReplay::Refused,
        Some(ProviderSendObservation { object, .. }) => ProviderPostReplay::Observe { object },
    }
}

/// Read rollback evidence only once the operation is fencing its original effects.
#[cfg_attr(verus_keep_ghost, verus_spec(open => ensures fenced_post_phase_rule(phase, open)))]
pub fn fenced_post_phase_is_open(phase: OpExecPhase) -> bool {
    matches!(phase, OpExecPhase::FencingRollback)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FencedPostCustody<'a> {
    pub allocation: AllocationIdentity<'a>,
    pub owner_member: &'a str,
    pub owner_epoch: u64,
    pub write_fence: u64,
}

/// Require both the original allocation and the currently held rollback fence.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures fenced_post_custody_rule(current, requested, matches)))]
pub fn fenced_post_custody_matches(
    current: &FencedPostCustody<'_>,
    requested: &FencedPostCustody<'_>,
) -> bool {
    allocation_identity_matches(&current.allocation, &requested.allocation)
        && current.owner_member == requested.owner_member
        && current.owner_epoch == requested.owner_epoch
        && current.write_fence == requested.write_fence
}

/// On the original action key, require the exact runtime from the rollback request, including absence.
#[cfg_attr(verus_keep_ghost, verus_spec(runtime => ensures fenced_post_runtime_rule(current_key, request_key, original, runtime)))]
pub fn fenced_post_runtime<'a, T>(
    current_key: &str,
    request_key: &str,
    original: &'a Option<T>,
) -> Option<&'a Option<T>> {
    if current_key == request_key {
        Some(original)
    } else {
        None
    }
}

/// Rule — A cleanup claim must name the exact object UID from the stored POST.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures cleanup_claim_uid_rule(object_uid, cleanup_uid, matches)))]
pub fn cleanup_claim_uid_matches(object_uid: &str, cleanup_uid: Option<&str>) -> bool {
    matches!(cleanup_uid, Some(uid) if uid == object_uid)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CheckpointPost<'a> {
    pub post: ProviderPostIdentity<'a>,
    pub object: Option<(&'a str, &'a str)>,
    pub refused: bool,
}

/// Borrow the retained cleanup only for the same stored POST, object and refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(cleanup => ensures retained_checkpoint_cleanup_rule(expected, observed, cleanup)))]
pub fn retained_checkpoint_cleanup<'a, C>(
    expected: &CheckpointPost<'_>,
    observed: Option<(CheckpointPost<'_>, &'a Option<C>)>,
) -> Option<&'a Option<C>> {
    let (record, cleanup) = observed?;
    if !provider_post_identity_matches(&expected.post, Some(record.post))
        || expected.refused != record.refused
    {
        return None;
    }
    match (expected.object, record.object) {
        (None, None) => Some(cleanup),
        (Some((uid, version)), Some((observed_uid, observed_version)))
            if uid == observed_uid && version == observed_version =>
        {
            Some(cleanup)
        }
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClaimCleanupUpdate<'a, P, O, C> {
    pub post_path: &'static str,
    pub post: &'a P,
    pub object_path: &'static str,
    pub object: &'a O,
    pub cleanup_path: &'static str,
    pub previous: &'a Option<C>,
    pub replacement_field: &'static str,
    pub replacement: &'a C,
}

/// Rule — Replace cleanup only under the same Claim POST, object and previous cleanup receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(update => ensures claim_cleanup_update_rule(post, object, previous, replacement, &update)))]
pub fn claim_cleanup_update<'a, P, O, C>(
    post: &'a P,
    object: &'a O,
    previous: &'a Option<C>,
    replacement: &'a C,
) -> ClaimCleanupUpdate<'a, P, O, C> {
    ClaimCleanupUpdate {
        post_path: "$op_create_provider_posts.claim.post",
        post,
        object_path: "$op_create_provider_posts.claim.object",
        object,
        cleanup_path: "$op_create_provider_posts.claim.claim_cleanup",
        previous,
        replacement_field: "op_create_provider_posts.claim.claim_cleanup",
        replacement,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CheckpointWrite<O> {
    /// The retained record is no longer the one that the caller read.
    Superseded,
    Invalid,
    Write(O),
}

/// Rule — A cleanup replaces only the record and the earlier cleanup the caller read, and only for the object of that record. A changed record is reported first.
#[cfg_attr(verus_keep_ghost, verus_spec(write =>
    requires observed matches Some((_, found)) ==> same_cleanup.requires((found, prior)),
    ensures checkpoint_write_rule(expected, observed, prior, same_cleanup, object, claim_uid, write)
))]
pub fn checkpoint_write<'a, C, O>(
    expected: &CheckpointPost<'_>,
    observed: Option<(CheckpointPost<'_>, &'a Option<C>)>,
    prior: &'a Option<C>,
    same_cleanup: impl FnOnce(&'a Option<C>, &'a Option<C>) -> bool,
    object: Option<(O, &str)>,
    claim_uid: Option<&str>,
) -> CheckpointWrite<O> {
    let Some(found) = retained_checkpoint_cleanup(expected, observed) else {
        return CheckpointWrite::Superseded;
    };
    if !same_cleanup(found, prior) {
        return CheckpointWrite::Superseded;
    }
    match object {
        Some((object, uid)) if cleanup_claim_uid_matches(uid, claim_uid) => {
            CheckpointWrite::Write(object)
        }
        _ => CheckpointWrite::Invalid,
    }
}

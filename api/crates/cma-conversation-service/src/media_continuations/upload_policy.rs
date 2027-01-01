//! Durable media upload identity, receipt and effect selection.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("upload_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct UploadRecordShape<'a> {
    pub id: &'a String,
    pub derived_id: &'a String,
    pub original: bool,
    pub has_derived_digest: bool,
    pub parent_fingerprint_bytes: usize,
    pub binding_generation: u64,
    pub source_generation: Option<u64>,
    pub source_expiry: i64,
}

// Rule — A durable upload has the original artifact, exact parent identity and a positive source window.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures upload_record_shape_rule(shape, result)))]
pub fn upload_record_shape_is_valid(shape: UploadRecordShape<'_>) -> bool {
    shape.id == shape.derived_id
        && shape.original
        && !shape.has_derived_digest
        && shape.parent_fingerprint_bytes == 64
        && shape.binding_generation > 0
        && shape.source_generation != Some(0)
        && shape.source_expiry > 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AttachmentReceiptFields<'a> {
    pub id: &'a String,
    pub agent: &'a String,
    pub name: &'a String,
    pub path: &'a String,
    pub size_bytes: u64,
    pub media_type: &'a String,
    pub digest: &'a String,
}

// Rule — Accept a persisted attachment receipt only when every field matches the expected original file.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_attachment_receipt_rule(&expected, &observed, result)))]
pub fn exact_attachment_receipt(
    expected: AttachmentReceiptFields<'_>,
    observed: AttachmentReceiptFields<'_>,
) -> bool {
    expected.id == observed.id
        && expected.agent == observed.agent
        && expected.name == observed.name
        && expected.path == observed.path
        && expected.size_bytes == observed.size_bytes
        && expected.media_type == observed.media_type
        && expected.digest == observed.digest
}

// Rule — A pending upload has no receipt. A completed upload must retain the exact original receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retained_upload_receipt_rule(&retained, valid)))]
pub fn retained_upload_receipt_is_valid(
    retained: Option<(AttachmentReceiptFields<'_>, AttachmentReceiptFields<'_>)>,
) -> bool {
    match retained {
        None => true,
        Some((expected, observed)) => exact_attachment_receipt(expected, observed),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct UploadParentBinding<'a> {
    pub fingerprint: &'a str,
    pub agent: &'a str,
    pub binding_generation: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ObservedParentBinding<'a> {
    pub fingerprint: &'a str,
    pub agent: &'a str,
    pub binding_generation: Option<u64>,
}

// Rule — A later parent read must attest the upload's exact Agent, fingerprint and revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures upload_parent_binding_rule(&expected, &observed, result)))]
pub fn upload_parent_binding_matches(
    expected: UploadParentBinding<'_>,
    observed: ObservedParentBinding<'_>,
) -> bool {
    expected.fingerprint == observed.fingerprint
        && expected.agent == observed.agent
        && observed.binding_generation == Some(expected.binding_generation)
}

// Rule — Require the exact byte count before checking the digest of the original upload.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures upload_size_rule(expected, observed, result)))]
pub fn upload_size_matches(expected: u64, observed: u64) -> bool {
    observed == expected
}

// Rule — File bytes must match the retained source digest before any file effect.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures upload_digest_rule(expected, observed, result)))]
pub fn upload_digest_matches(expected: &str, observed: &str) -> bool {
    expected == observed
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UploadBodyConflict;

// Rule — Permit upload or replay only with the expected byte count and a matching observed digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures upload_body_admission_rule(expected_size, observed_size, expected_digest, observed_digest, result)))]
pub fn admit_upload_body(
    expected_size: u64,
    observed_size: u64,
    expected_digest: &str,
    observed_digest: Option<&str>,
) -> Result<(), UploadBodyConflict> {
    let digest_matches = match observed_digest {
        Some(digest) => upload_digest_matches(expected_digest, digest),
        None => false,
    };
    if !upload_size_matches(expected_size, observed_size) || !digest_matches {
        Err(UploadBodyConflict)
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UploadAction {
    RevalidateThenReplay,
    RevalidateThenWriteAndConfirm,
}

// Rule — A retained receipt selects replay, while a pending upload revalidates before writing and again after persistence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures upload_action_rule(has_receipt, result)))]
pub fn upload_action(has_receipt: bool) -> UploadAction {
    if has_receipt {
        UploadAction::RevalidateThenReplay
    } else {
        UploadAction::RevalidateThenWriteAndConfirm
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaAccessObservation {
    StoreUnavailable,
    StoreCorrupt,
    StoreConflict,
    MembershipUnavailable,
    RevalidationRequired,
    Refused,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaAccessFailure {
    Unavailable,
    Forbidden,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaAccessSource {
    StoreUnavailable,
    StoreCorrupt,
    StoreConflict,
    MembershipUnavailable,
    AccessRevalidationRequired,
    AccountDeletionInProgress,
    OwnerAgentSandboxMissing,
    AccessNotFound,
    AccessForbidden,
    AccessUnsafeInteractiveShare,
    MembershipNotMember,
    MembershipInvalidEvidence,
    StoreShareRecipientUnavailable,
    StoreNotFound,
    StoreAgentSandboxAbsent,
    StoreUnsafeInteractiveShare,
    StoreCapacity,
    StoreInvalid,
    StoreIdempotencyConflict,
}

// Rule — Preserve all five transient access observations and classify every other denial as refused.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures media_access_observation_rule(source, result)))]
pub fn observe_media_access(source: MediaAccessSource) -> MediaAccessObservation {
    match source {
        MediaAccessSource::StoreUnavailable => MediaAccessObservation::StoreUnavailable,
        MediaAccessSource::StoreCorrupt => MediaAccessObservation::StoreCorrupt,
        MediaAccessSource::StoreConflict => MediaAccessObservation::StoreConflict,
        MediaAccessSource::MembershipUnavailable => MediaAccessObservation::MembershipUnavailable,
        MediaAccessSource::AccessRevalidationRequired => MediaAccessObservation::RevalidationRequired,
        MediaAccessSource::AccountDeletionInProgress
        | MediaAccessSource::OwnerAgentSandboxMissing
        | MediaAccessSource::AccessNotFound
        | MediaAccessSource::AccessForbidden
        | MediaAccessSource::AccessUnsafeInteractiveShare
        | MediaAccessSource::MembershipNotMember
        | MediaAccessSource::MembershipInvalidEvidence
        | MediaAccessSource::StoreShareRecipientUnavailable
        | MediaAccessSource::StoreNotFound
        | MediaAccessSource::StoreAgentSandboxAbsent
        | MediaAccessSource::StoreUnsafeInteractiveShare
        | MediaAccessSource::StoreCapacity
        | MediaAccessSource::StoreInvalid
        | MediaAccessSource::StoreIdempotencyConflict => MediaAccessObservation::Refused,
    }
}

// Rule — Wait for transient authority effects and refuse all other denied media access.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures media_access_failure_rule(observed, result)))]
pub fn media_access_failure(observed: MediaAccessObservation) -> MediaAccessFailure {
    match observed {
        MediaAccessObservation::StoreUnavailable
        | MediaAccessObservation::StoreCorrupt
        | MediaAccessObservation::StoreConflict
        | MediaAccessObservation::MembershipUnavailable
        | MediaAccessObservation::RevalidationRequired => MediaAccessFailure::Unavailable,
        MediaAccessObservation::Refused => MediaAccessFailure::Forbidden,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum UploadAuthorityFailure<E> {
    CustodyUnavailable,
    CustodyRefused,
    Resource(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum UploadAuthorityRoute<E> {
    Unavailable,
    Forbidden,
    Resource(E),
}

// Rule — Retry unavailable custody, refuse other custody errors and retain the original resource error.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures media_upload_authority_rule(&observed, &route)))]
pub fn media_upload_authority_failure<E>(observed: UploadAuthorityFailure<E>) -> UploadAuthorityRoute<E> {
    match observed {
        UploadAuthorityFailure::CustodyUnavailable => UploadAuthorityRoute::Unavailable,
        UploadAuthorityFailure::CustodyRefused => UploadAuthorityRoute::Forbidden,
        UploadAuthorityFailure::Resource(error) => UploadAuthorityRoute::Resource(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SupplementAdmissionFailure<E> {
    LedgerUnavailable,
    LedgerCorrupt,
    LedgerQueueFull,
    LedgerIdempotencyConflict,
    LedgerConflict,
    AuthorityUnavailable,
    Resource(E),
    Input,
    Refused,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SupplementAdmissionRoute<E> {
    Unavailable,
    Conflict,
    Invalid,
    Forbidden,
    Resource(E),
}

// Rule — Preserve the retry, conflict and input error classes of the original media supplement.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures media_supplement_admission_rule(&observed, &route)))]
pub fn media_supplement_admission_failure<E>(
    observed: SupplementAdmissionFailure<E>,
) -> SupplementAdmissionRoute<E> {
    match observed {
        SupplementAdmissionFailure::LedgerUnavailable
        | SupplementAdmissionFailure::LedgerCorrupt
        | SupplementAdmissionFailure::LedgerQueueFull
        | SupplementAdmissionFailure::AuthorityUnavailable => SupplementAdmissionRoute::Unavailable,
        SupplementAdmissionFailure::LedgerIdempotencyConflict
        | SupplementAdmissionFailure::LedgerConflict => SupplementAdmissionRoute::Conflict,
        SupplementAdmissionFailure::Input => SupplementAdmissionRoute::Invalid,
        SupplementAdmissionFailure::Refused => SupplementAdmissionRoute::Forbidden,
        SupplementAdmissionFailure::Resource(error) => SupplementAdmissionRoute::Resource(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AttachmentWriterFailure<C> {
    RuntimeCapacity(C),
    Invalid,
    TooLarge,
    NotReady,
    Unsupported,
    Conflict,
    Resource(MediaAccessFailure),
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaWriterFailure<C> {
    RuntimeCapacity(C),
    Invalid,
    TooLarge,
    NotReady,
    Conflict,
    Forbidden,
    Unavailable,
}

// Rule — Preserve attachment error classes and carry the original capacity reason across the media boundary.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures media_writer_failure_rule(&observed, &result)))]
pub fn media_writer_failure<C: Copy>(
    observed: AttachmentWriterFailure<C>,
) -> MediaWriterFailure<C> {
    match observed {
        AttachmentWriterFailure::RuntimeCapacity(capacity) => {
            MediaWriterFailure::RuntimeCapacity(capacity)
        }
        AttachmentWriterFailure::Invalid => MediaWriterFailure::Invalid,
        AttachmentWriterFailure::TooLarge => MediaWriterFailure::TooLarge,
        AttachmentWriterFailure::NotReady | AttachmentWriterFailure::Unsupported => {
            MediaWriterFailure::NotReady
        }
        AttachmentWriterFailure::Conflict => MediaWriterFailure::Conflict,
        AttachmentWriterFailure::Unavailable => MediaWriterFailure::Unavailable,
        AttachmentWriterFailure::Resource(error) => match error {
            MediaAccessFailure::Unavailable => MediaWriterFailure::Unavailable,
            MediaAccessFailure::Forbidden => MediaWriterFailure::Forbidden,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum MediaEvidence {
    AttachmentLookup,
    CompletedWrite,
    SupplementUpload,
    ContinuationAuthority,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MissingMediaEvidence {
    NotFound,
    Unavailable,
    NotReady,
    Forbidden,
}

// Rule — Return the exact stored evidence or the absence error for the caller's use.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures required_evidence_rule(&evidence, purpose, &result)))]
pub fn require_media_evidence<T>(
    evidence: Option<T>,
    purpose: MediaEvidence,
) -> Result<T, MissingMediaEvidence> {
    match evidence {
        Some(evidence) => Ok(evidence),
        None => Err(match purpose {
            MediaEvidence::AttachmentLookup => MissingMediaEvidence::NotFound,
            MediaEvidence::CompletedWrite => MissingMediaEvidence::Unavailable,
            MediaEvidence::SupplementUpload => MissingMediaEvidence::NotReady,
            MediaEvidence::ContinuationAuthority => MissingMediaEvidence::Forbidden,
        }),
    }
}

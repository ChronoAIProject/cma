//! Document admission and transition rules over facts supplied by the service.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_DOCUMENT_BYTES: usize = 1024 * 1024;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_DOCUMENT_PAGE: u16 = 50;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_REVISIONS: usize = 256;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_COMMENTS: usize = 256;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_RECEIPTS: usize = 1024;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_GRANTS: usize = 128;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_LINKS: usize = 32;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const MAX_METADATA_BYTES: usize = 12 * 1024 * 1024;
// One bounded receipt per live grant/link remains available for owner revocation.
// Normal writes never consume this reserve, including when metadata fills first.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const REVOCATION_RECEIPT_BYTES: usize = 4096;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum DocumentError {
    #[cfg_attr(not(verus_keep_ghost), error("account deletion is in progress"))]
    AccountDeletionInProgress,
    #[cfg_attr(not(verus_keep_ghost), error("share recipient is unavailable"))]
    ShareRecipientUnavailable,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("Choose a CMA user with a valid recipient identifier")
    )]
    InvalidShareRecipient,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("Recipient lookup is temporarily unavailable. Try again.")
    )]
    RecipientDirectoryUnavailable,
    #[cfg_attr(not(verus_keep_ghost), error("Document request is invalid"))]
    Invalid,
    #[cfg_attr(not(verus_keep_ghost), error("Document request is invalid"))]
    SourceTooLarge,
    #[cfg_attr(not(verus_keep_ghost), error("Document is unavailable to this caller"))]
    NotFound,
    #[cfg_attr(not(verus_keep_ghost), error("Document revision changed"))]
    Conflict,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("Idempotency key identifies another request")
    )]
    IdempotencyConflict,
    #[cfg_attr(not(verus_keep_ghost), error("Document capacity reached"))]
    Capacity,
    #[cfg_attr(not(verus_keep_ghost), error("Document capacity reached"))]
    QuotaExceeded(DocumentQuotaRefusal),
    #[cfg_attr(not(verus_keep_ghost), error("Document storage is unavailable"))]
    Unavailable,
    #[cfg_attr(not(verus_keep_ghost), error("Document integrity verification failed"))]
    Corrupt,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum DocumentPermission {
    Read,
    Comment,
}
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum DocumentAccess {
    Owner,
    Read,
    Comment,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DocumentQuotaRefusal {
    pub document_count: bool,
    pub retained_bytes: bool,
    pub retained_objects: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_SOURCE_GENERATION: u64 = 0x001f_ffff_ffff_ffff;

/// Rule — Owner authority wins, otherwise the strongest live grant or link wins.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures access_result(owner, direct, link, result)))]
pub fn access(
    owner: bool,
    direct: Option<DocumentPermission>,
    link: Option<DocumentPermission>,
) -> Result<DocumentAccess, DocumentError> {
    use DocumentPermission::*;
    if owner {
        return Ok(DocumentAccess::Owner);
    }
    match (direct, link) {
        (Some(Comment), _) | (_, Some(Comment)) => Ok(DocumentAccess::Comment),
        (Some(Read), _) | (_, Some(Read)) => Ok(DocumentAccess::Read),
        _ => Err(DocumentError::NotFound),
    }
}

/// Rule — A read grant alone cannot authorize a comment.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures comment_result(access, result)))]
pub fn may_comment(access: DocumentAccess) -> Result<(), DocumentError> {
    if matches!(access, DocumentAccess::Read) {
        Err(DocumentError::NotFound)
    } else {
        Ok(())
    }
}

/// Rule — A comment is removable by the owner or its author.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_result(owner, author, result)))]
pub fn may_remove_comment(owner: bool, author: bool) -> Result<(), DocumentError> {
    if owner || author {
        Ok(())
    } else {
        Err(DocumentError::NotFound)
    }
}

/// Rule — A registered recipient must have a distinct, canonical ASCII subject.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recipient_result(bytes, canonical, own, result)))]
pub fn valid_recipient(bytes: usize, canonical: bool, own: bool) -> bool {
    bytes > 0 && bytes <= 255 && canonical && !own
}

/// Rule — Runtime publication needs the same confirmed identity and, for an existing document, matching ownership and authorship.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_result(unchanged, attribution, result)))]
pub fn publication(
    unchanged: bool,
    attribution: Option<(bool, bool)>,
) -> Result<(), DocumentError> {
    if !unchanged || matches!(attribution, Some((false, _)) | Some((_, false))) {
        Err(DocumentError::NotFound)
    } else {
        Ok(())
    }
}

/// Rule — A new source is nonempty, bounded and free of NUL.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures source_result(bytes, has_nul, result)))]
pub fn valid_source(bytes: usize, has_nul: bool) -> bool {
    bytes != 0 && bytes <= MAX_DOCUMENT_BYTES && !has_nul
}

/// Rule — Oversized owner writes take precedence over invalid request fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures request_result(bytes, valid, result)))]
pub fn owner_write(bytes: usize, valid: bool) -> Result<(), DocumentError> {
    if bytes > MAX_DOCUMENT_BYTES {
        Err(DocumentError::SourceTooLarge)
    } else if !valid {
        Err(DocumentError::Invalid)
    } else {
        Ok(())
    }
}

/// Rule — A title needs visible text and no controls within the byte limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_result(bytes, visible, controls, result)))]
pub fn valid_title(bytes: usize, visible: bool, controls: bool) -> bool {
    visible && bytes <= 240 && !controls
}

/// Rule — Comments require nonblank text without NUL and fit within 8192 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures body_result(bytes, visible, has_nul, result)))]
pub fn valid_comment(bytes: usize, visible: bool, has_nul: bool) -> bool {
    visible && bytes <= 8192 && !has_nul
}

/// Rule — An operation key is one to 255 printable non-space ASCII bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_result(bytes, printable, result)))]
pub fn operation_key(bytes: usize, printable: bool) -> Result<(), DocumentError> {
    if bytes == 0 || bytes > 255 || !printable {
        Err(DocumentError::Invalid)
    } else {
        Ok(())
    }
}

/// Rule — Page limits include both endpoints.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures page_result(limit, result)))]
pub fn page_limit(limit: u16) -> Result<(), DocumentError> {
    if limit == 0 || limit > MAX_DOCUMENT_PAGE {
        Err(DocumentError::Invalid)
    } else {
        Ok(())
    }
}

/// Rule — An ordinary write spends a receipt before checking its revision. Only enabled revocations may use the reserve.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revision_result(receipts, reserve, revoke, previous, expected, result)))]
pub fn next_revision(
    receipts: usize,
    reserve: bool,
    revoke: bool,
    previous: u64,
    expected: Option<u64>,
) -> Result<u64, DocumentError> {
    if !(reserve && revoke) && receipts >= MAX_RECEIPTS {
        return Err(DocumentError::Capacity);
    }
    if let Some(expected) = expected {
        if expected != previous {
            return Err(DocumentError::Conflict);
        }
    }
    match previous.checked_add(1) {
        Some(next) => Ok(next),
        None => Err(DocumentError::Capacity),
    }
}

/// Rule — The next immutable revision must fit the history cap.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures history_result(count, result)))]
pub fn append_revision(count: usize) -> Result<(), DocumentError> {
    if count >= MAX_REVISIONS {
        Err(DocumentError::Capacity)
    } else {
        Ok(())
    }
}

/// Rule — Changing an existing grant remains available at the limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grant_result(count, existing, result)))]
pub fn grant(count: usize, existing: bool) -> Result<(), DocumentError> {
    if !existing && count >= MAX_GRANTS {
        Err(DocumentError::Capacity)
    } else {
        Ok(())
    }
}

/// Rule — A full link set refuses before duplicate-token detection.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures link_result(count, duplicate, result)))]
pub fn add_link(count: usize, duplicate: bool) -> Result<(), DocumentError> {
    if count >= MAX_LINKS {
        Err(DocumentError::Capacity)
    } else if duplicate {
        Err(DocumentError::Conflict)
    } else {
        Ok(())
    }
}

/// Rule — A comment targets an existing source revision, defaulting to the latest source.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures target_result(count, requested, latest, exists, result)))]
pub fn comment_target(
    count: usize,
    requested: Option<u64>,
    latest: u64,
    exists: bool,
) -> Result<u64, DocumentError> {
    if count >= MAX_COMMENTS {
        return Err(DocumentError::Capacity);
    }
    if !exists {
        return Err(DocumentError::Invalid);
    }
    Ok(requested.unwrap_or(latest))
}

/// Rule — Stored revisions must increase strictly and never exceed the aggregate revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures order_result(previous, revision, current, result)))]
pub fn ordered_revision(previous: u64, revision: u64, current: u64) -> bool {
    previous < revision && revision <= current
}

/// Rule — A stored document has a representable revision and bounded history and policy collections.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures counts_result(revision, source, history, grants, links, comments, receipts, result)))]
pub fn stored_counts(
    revision: u64,
    source: u64,
    history: usize,
    grants: usize,
    links: usize,
    comments: usize,
    receipts: usize,
) -> bool {
    revision > 0
        && revision <= i64::MAX as u64
        && source <= revision
        && history > 0
        && history <= MAX_REVISIONS
        && grants <= MAX_GRANTS
        && links <= MAX_LINKS
        && comments <= MAX_COMMENTS
        && receipts <= MAX_RECEIPTS + MAX_GRANTS + MAX_LINKS - grants - links
}

/// Rule — Each vacant grant or link slot releases one bounded revocation receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metadata_result(grants, links, bytes, result)))]
pub fn metadata_fits(grants: usize, links: usize, bytes: usize) -> bool {
    if grants > MAX_GRANTS || links > MAX_LINKS {
        return false;
    }
    let removed = MAX_GRANTS + MAX_LINKS - grants - links;
    bytes <= MAX_METADATA_BYTES + removed * REVOCATION_RECEIPT_BYTES
}

/// Rule — Only an enabled revocation can use the larger reader envelope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures write_result(enabled, revoke, receipts, bytes, result)))]
pub fn write_fits(enabled: bool, revoke: bool, receipts: usize, bytes: usize) -> bool {
    (enabled && revoke) || (receipts <= MAX_RECEIPTS && bytes <= MAX_METADATA_BYTES)
}

/// Rule — A missing record hides the owner. A different request cannot replay a durable result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replay_result(owner, same, result)))]
pub fn replay(owner: bool, same: bool) -> Result<(), DocumentError> {
    if !owner {
        Err(DocumentError::NotFound)
    } else if !same {
        Err(DocumentError::IdempotencyConflict)
    } else {
        Ok(())
    }
}

/// Rule — A deletion receipt advances the exact owner revision once.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_result(current, expected, result)))]
pub fn deletion_revision(current: u64, expected: u64) -> Result<u64, DocumentError> {
    if current != expected {
        return Err(DocumentError::Conflict);
    }
    match expected.checked_add(1) {
        Some(next) => Ok(next),
        None => Err(DocumentError::Capacity),
    }
}

/// Rule — A source generation must fit the storage service's exact integer range.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures generation_result(generation, result)))]
pub fn valid_generation(generation: u64) -> bool {
    generation != 0 && generation <= MAX_SOURCE_GENERATION
}

/// Rule — The next generation never wraps or exceeds the storage fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures advance_result(value, result)))]
pub fn advance(value: u64) -> Result<u64, DocumentError> {
    if value < MAX_SOURCE_GENERATION {
        Ok(value + 1)
    } else {
        Err(DocumentError::Capacity)
    }
}

/// Rule — A reservation reports every exceeded dimension, including overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quota_result(usage, additions, limits, result)))]
pub fn quota(usage: [u64; 3], additions: [u64; 3], limits: [u64; 3]) -> Result<(), DocumentError> {
    let document_count = additions[0] > limits[0].saturating_sub(usage[0]) || usage[0] > limits[0];
    let retained_bytes = additions[1] > limits[1].saturating_sub(usage[1]) || usage[1] > limits[1];
    let retained_objects =
        additions[2] > limits[2].saturating_sub(usage[2]) || usage[2] > limits[2];
    if document_count || retained_bytes || retained_objects {
        Err(DocumentError::QuotaExceeded(DocumentQuotaRefusal {
            document_count,
            retained_bytes,
            retained_objects,
        }))
    } else {
        Ok(())
    }
}

/// Rule — A digest or identifier suffix has the requested width and only lowercase hexadecimal digits.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hex_result(bytes@, width, result)))]
pub fn lower_hex(bytes: &[u8], width: usize) -> bool {
    if bytes.len() != width {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant i <= bytes.len(), hex_prefix(bytes@, i as int), decreases bytes.len() - i))]
    while i < bytes.len() {
        let byte = bytes[i];
        if !(byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)) {
            return false;
        }
        i += 1;
    }
    true
}

/// Rule — A subject has no control characters and fits the stored identity bound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures subject_result(bytes, controls, result)))]
pub fn valid_subject(bytes: usize, controls: bool) -> bool {
    bytes != 0 && bytes <= 255 && !controls
}

/// Rule — A caller without a usable subject or sandbox authority cannot discover documents.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures principal_result(subject, authorized, result)))]
pub fn principal(subject: bool, authorized: bool) -> Result<(), DocumentError> {
    if !subject || !authorized {
        Err(DocumentError::NotFound)
    } else {
        Ok(())
    }
}

/// Rule — A runtime update needs a valid title, source or both, and invalid input wins before authentication.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures update_result(title, source, result)))]
pub fn valid_update(title: Option<bool>, source: Option<bool>) -> bool {
    !matches!(title, Some(false))
        && !matches!(source, Some(false))
        && (title.is_some() || source.is_some())
}

/// Rule — An existing runtime attribution must match a valid origin label.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures origin_result(attribution, result)))]
pub fn valid_origin(attribution: Option<(bool, bool)>) -> bool {
    match attribution {
        None => true,
        Some((valid, matching)) => valid && matching,
    }
}

/// Rule — The source returned by storage must have the recorded size and digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures integrity_result(actual, recorded, matching, result)))]
pub fn source_integrity(actual: usize, recorded: u64, matching: bool) -> Result<(), DocumentError> {
    if actual > MAX_DOCUMENT_BYTES || actual as u64 != recorded || !matching {
        Err(DocumentError::Corrupt)
    } else {
        Ok(())
    }
}

/// Rule — A persisted revision must agree with the final immutable entry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures last_result(current, last, same_title, same_digest, same_size, result)))]
pub fn last_revision(
    current: u64,
    last: u64,
    same_title: bool,
    same_digest: bool,
    same_size: bool,
) -> bool {
    current == last && same_title && same_digest && same_size
}

/// Rule — Deletion receipts identify the owner and exact key before the expected revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures tombstone_result(owner, key, revision, result)))]
pub fn tombstone_replay(owner: bool, key: bool, revision: bool) -> Result<(), DocumentError> {
    if !owner || !key {
        Err(DocumentError::NotFound)
    } else if !revision {
        Err(DocumentError::IdempotencyConflict)
    } else {
        Ok(())
    }
}

/// Rule — Only the immediately following revision can replace a stored document.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replacement_result(previous, proposed, result)))]
pub fn replacement(previous: u64, proposed: u64) -> Result<(), DocumentError> {
    if previous.checked_add(1) == Some(proposed) {
        Ok(())
    } else {
        Err(DocumentError::Corrupt)
    }
}

/// Rule — An unframed write recognizes both receipt formats. A fenced write requires version two.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures frame_result(fenced, version, result)))]
pub fn receipt_frame(fenced: bool, version: u64) -> bool {
    version == 2 || (!fenced && version == 1)
}

/// Rule — A deletion acknowledgement must prove the exact key, generation and version two fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_receipt_result(error, deleted, key, generation, version, result)))]
pub fn deletion_receipt(
    error: bool,
    deleted: bool,
    key: bool,
    generation: bool,
    version: u64,
) -> Result<(), DocumentError> {
    if error || !deleted || !key || !generation || version != 2 {
        Err(DocumentError::Corrupt)
    } else {
        Ok(())
    }
}

/// Rule — Deletion requires a generation later than the initial source.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delete_generation_result(generation, result)))]
pub fn delete_generation(generation: u64) -> bool {
    generation > 1 && generation <= MAX_SOURCE_GENERATION
}

/// Rule — A storage response must fit the remaining byte budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures chunk_result(buffered, incoming, limit, result)))]
pub fn chunk_fits(buffered: usize, incoming: usize, limit: usize) -> bool {
    buffered.saturating_add(incoming) <= limit
}

/// Rule — An omitted page limit defaults to 25.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures page_size_result(limit, result)))]
pub fn page_size(limit: Option<u16>) -> usize {
    usize::from(limit.unwrap_or(25))
}

/// Rule — Reject a request with a malformed recipient before checking the account or directory.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recipient_admission_result(valid, erasing, registered, result)))]
pub fn recipient_admission(
    valid: bool,
    erasing: bool,
    registered: bool,
) -> Result<(), DocumentError> {
    if !valid {
        Err(DocumentError::InvalidShareRecipient)
    } else if erasing || !registered {
        Err(DocumentError::ShareRecipientUnavailable)
    } else {
        Ok(())
    }
}

/// Rule — Publication binds the current immutable source to its owner, ID and creation or edit revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_source_result(owner, document, current, source, edit, result)))]
pub fn publication_source(
    owner: bool,
    document: bool,
    current: u64,
    source: u64,
    edit: Option<u64>,
) -> Result<(), DocumentError> {
    if !owner || !document || source != current {
        return Err(DocumentError::Corrupt);
    }
    match edit {
        None if current == 1 => Ok(()),
        Some(expected) => replacement(expected, current),
        _ => Err(DocumentError::Corrupt),
    }
}

/// Rule — An absent source fence means a first-generation write.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures write_generation_result(generation, result)))]
pub fn write_generation(generation: Option<u64>) -> u64 {
    generation.unwrap_or(1)
}

/// Rule — A valid reservation names the correct owner, document and immutable digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reservation_result(owner, id, digest, size, result)))]
pub fn reservation(owner: bool, id: bool, digest: bool, size: u64) -> Result<(), DocumentError> {
    if owner && id && digest && size > 0 && size <= MAX_DOCUMENT_BYTES as u64 {
        Ok(())
    } else {
        Err(DocumentError::Invalid)
    }
}

/// Rule — A tombstone links consecutive revisions of a live document.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures tombstone_revision_result(previous, deleted, result)))]
pub fn tombstone_revision(previous: u64, deleted: u64) -> bool {
    previous != 0 && previous.checked_add(1) == Some(deleted)
}

/// Rule — A client may delete only if the rollout is enabled and the quota snapshot is ready.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_available_result(enabled, ready, result)))]
pub fn deletion_available(enabled: bool, ready: bool) -> bool {
    enabled && ready
}

/// Rule — The initial activation row is required once the quota, baseline or generation gate is on.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activation_result(enabled, required, generations, ready, result)))]
pub fn activation(
    enabled: bool,
    required: bool,
    generations: bool,
    ready: Option<bool>,
) -> Result<bool, DocumentError> {
    match ready {
        None if !enabled && !required && !generations => Ok(false),
        Some(true) if enabled => Ok(true),
        _ => Err(DocumentError::Unavailable),
    }
}

/// Rule — A replayed mutation must match the recorded fingerprint.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fingerprint_result(matching, result)))]
pub fn mutation_replay(matching: bool) -> Result<(), DocumentError> {
    if matching {
        Ok(())
    } else {
        Err(DocumentError::IdempotencyConflict)
    }
}

/// Rule — A deleted or absent grant cannot be revoked again by a different request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revocation_result(present, result)))]
pub fn revocation(present: bool) -> Result<(), DocumentError> {
    if present {
        Ok(())
    } else {
        Err(DocumentError::NotFound)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceState {
    Reserved,
    Published,
    DeletePending,
    Settled,
}

/// Rule — A live reservation may be renewed. A publisher must also hold the exact generation and reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewal_result(state, publish, result)))]
pub fn renewal(state: SourceState, publish: Option<(bool, bool)>) -> Result<(), DocumentError> {
    let live = matches!(state, SourceState::Reserved | SourceState::Published);
    match publish {
        None if !live => Err(DocumentError::Unavailable),
        Some((generation, reservation)) if !(live && generation && reservation) => {
            Err(DocumentError::Conflict)
        }
        _ => Ok(()),
    }
}

/// Rule — A fresh delete advances the generation. An expired claim retains its original delete generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_result(state, lease_valid, expired, generation, pending, result)))]
pub fn delete_claim(
    state: SourceState,
    lease_valid: bool,
    expired: bool,
    generation: u64,
    pending: Option<u64>,
) -> Result<u64, DocumentError> {
    if !lease_valid {
        return Err(DocumentError::Invalid);
    }
    match state {
        SourceState::Reserved | SourceState::Published => advance(generation),
        SourceState::DeletePending if expired => match pending {
            Some(value) => Ok(value),
            None => Err(DocumentError::Corrupt),
        },
        _ => Err(DocumentError::Conflict),
    }
}

/// Rule — Only the current delete claimant may settle the exact pending generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settlement_result(state, generation, holder, result)))]
pub fn settlement(state: SourceState, generation: bool, holder: bool) -> Result<(), DocumentError> {
    if matches!(state, SourceState::DeletePending) && generation && holder {
        Ok(())
    } else {
        Err(DocumentError::Conflict)
    }
}

/// Rule — Recreation follows a settled deletion and advances from its delete generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recreation_result(state, deleted, result)))]
pub fn recreation(state: SourceState, deleted: Option<u64>) -> Result<u64, DocumentError> {
    if !matches!(state, SourceState::Settled) {
        return Err(DocumentError::Conflict);
    }
    match deleted {
        Some(generation) => advance(generation),
        None => Err(DocumentError::Corrupt),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChargeEffect {
    Skip,
    InsertDocument,
    OpenSlot,
    InsertObject,
    ChargeOwner {
        documents: u64,
        bytes: u64,
        objects: u64,
    },
    ReserveAuthority {
        generations: bool,
    },
}

/// Rule — A new source increments the owner ledger once. Only the first object creates a document slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures charge_result(usage, limits, new_document, bytes, generations, result)))]
pub fn charge_plan(
    usage: [u64; 3],
    limits: [u64; 3],
    new_document: bool,
    bytes: u64,
    generations: bool,
) -> Result<[ChargeEffect; 5], DocumentError> {
    use ChargeEffect::*;
    let documents = if new_document { 1 } else { 0 };
    match quota(usage, [documents, bytes, 1], limits) {
        Err(error) => Err(error),
        Ok(()) => Ok([
            if new_document { InsertDocument } else { Skip },
            if new_document && generations {
                OpenSlot
            } else {
                Skip
            },
            InsertObject,
            ChargeOwner {
                documents,
                bytes,
                objects: 1,
            },
            ReserveAuthority { generations },
        ]),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitTarget {
    Recipient,
    Source,
    Metadata,
}

/// Rule — A grant must fence the recipient. Otherwise a new source needs a combined commit and a metadata-only edit needs a single CAS.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures commit_target_result(grant, source, result)))]
pub fn commit_target(grant: bool, source: bool) -> CommitTarget {
    if grant {
        CommitTarget::Recipient
    } else if source {
        CommitTarget::Source
    } else {
        CommitTarget::Metadata
    }
}

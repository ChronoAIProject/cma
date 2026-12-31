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
pub enum DocumentError {
    AccountDeletionInProgress,
    ShareRecipientUnavailable,
    InvalidShareRecipient,
    RecipientDirectoryUnavailable,
    Invalid,
    SourceTooLarge,
    NotFound,
    Conflict,
    IdempotencyConflict,
    Capacity,
    QuotaExceeded(DocumentQuotaRefusal),
    Unavailable,
    Corrupt,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentPermission {
    Read,
    Comment,
}
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

/// Rule — A stored record must have owner access and its canonical lowercase title.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_owner_title_result(record, stored, lowercase, result)))]
pub fn stored_owner_title(record: &DocumentView, stored: &str, lowercase: &str) -> bool {
    stored == lowercase && matches!(record.access, DocumentAccess::Owner)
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone)]
pub struct UpdateDocument {
    pub expected_revision: u64,
    pub title: Option<String>,
    pub markdown: Option<String>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone)]
pub struct GrantDocument {
    pub expected_revision: u64,
    pub permission: DocumentPermission,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone)]
pub struct CreateDocumentLink {
    pub expected_revision: u64,
    pub permission: DocumentPermission,
    /// Caller-generated 256-bit random value. Only its digest is retained.
    pub token: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone)]
pub struct CreateDocumentComment {
    pub body: String,
    pub document_revision: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentShare {
    pub subject: String,
    pub permission: DocumentPermission,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentLink {
    pub id: String,
    pub permission: DocumentPermission,
    pub created_at: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone)]
pub struct StoredLink {
    pub metadata: DocumentLink,
    pub token_sha256: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentRevision {
    pub revision: u64,
    pub title: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub created_at: String,
    pub author_subject: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone)]
pub struct StoredRevision {
    pub metadata: DocumentRevision,
    pub object_key: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentView {
    pub id: String,
    pub owner_subject: String,
    pub title: String,
    pub revision: u64,
    pub source_revision: u64,
    pub sha256: String,
    pub size_bytes: u64,
    pub created_at: String,
    pub updated_at: String,
    pub origin_agent_id: Option<String>,
    pub access: DocumentAccess,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Command {
    Update(UpdateDocument),
    Grant(String, GrantDocument),
    Revoke(String, u64),
    Link(CreateDocumentLink),
    RevokeLink(String, u64),
    Comment(CreateDocumentComment),
    RemoveComment(String, u64),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct MutationPolicy {
    pub expected: Option<u64>,
    pub owner_only: bool,
    pub revokes_access: bool,
    pub operation: &'static str,
}

/// Rule — A command fixes the authority, revision, receipt operation and reserve eligibility together.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mutation_policy_result(command, result)))]
pub fn mutation_policy(command: &Command) -> MutationPolicy {
    use Command::*;
    let (expected, operation) = match command {
        Update(v) => (Some(v.expected_revision), "update"),
        Grant(_, v) => (Some(v.expected_revision), "grant"),
        Revoke(_, v) => (Some(*v), "revoke"),
        Link(v) => (Some(v.expected_revision), "link"),
        RevokeLink(_, v) => (Some(*v), "revoke_link"),
        Comment(_) => (None, "comment"),
        RemoveComment(_, v) => (Some(*v), "remove_comment"),
    };
    MutationPolicy {
        expected,
        operation,
        owner_only: !matches!(command, Comment(_) | RemoveComment(..)),
        revokes_access: matches!(command, Revoke(..) | RevokeLink(..)),
    }
}

/// Rule — The first grant for this subject supplies the direct right.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures direct_result(shares@, subject, result)))]
pub fn direct_permission(shares: &[DocumentShare], subject: &str) -> Option<DocumentPermission> {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant i <= shares.len(), no_share(shares@, subject, i as int), decreases shares.len() - i))]
    while i < shares.len() {
        if shares[i].subject.as_str() == subject {
            return Some(shares[i].permission);
        }
        i += 1;
    }
    None
}

/// Rule — Select the first linked permission for the presented token digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures linked_result(links@, digest, result)))]
pub fn linked_permission(links: &[StoredLink], digest: &str) -> Option<DocumentPermission> {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant i <= links.len(), no_link(links@, digest, i as int), decreases links.len() - i))]
    while i < links.len() {
        if links[i].token_sha256.as_str() == digest {
            return Some(links[i].metadata.permission);
        }
        i += 1;
    }
    None
}

/// Rule — A source reference must name the exact immutable revision and match all object fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reference_result(revisions@, revision, sha, bytes, key, result)))]
pub fn references(
    revisions: &[StoredRevision],
    revision: u64,
    sha: &str,
    bytes: u64,
    key: &str,
) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant i <= revisions.len(), no_reference(revisions@, revision, sha, bytes, key, i as int), decreases revisions.len() - i))]
    while i < revisions.len() {
        let candidate = &revisions[i];
        if candidate.metadata.revision == revision
            && candidate.metadata.sha256.as_str() == sha
            && candidate.metadata.size_bytes == bytes
            && candidate.object_key.as_str() == key
        {
            return true;
        }
        i += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentSourceReservation {
    pub owner_hash: String,
    pub document_id: String,
    pub sha256: String,
    pub bytes: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Authority {
    pub source: DocumentSourceReservation,
    pub state: SourceState,
    pub generation: u64,
    pub reservation: String,
    pub fence: u64,
    pub delete_generation: Option<u64>,
    pub updated_at: i64,
    pub lease: Option<Lease>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lease {
    pub holder: String,
    pub until: i64,
}

/// Rule — Renew the current source fence. Publishing also requires the exact reservation and marks the source published.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renew_authority_result(old(authority), final(authority), now, publish, result)))]
pub fn renew_authority(
    authority: &mut Authority,
    now: i64,
    publish: Option<(u64, &str)>,
) -> Result<(), DocumentError> {
    renewal(
        authority.state,
        match publish {
            Some((generation, reservation)) => Some((
                authority.generation == generation,
                authority.reservation.as_str() == reservation,
            )),
            None => None,
        },
    )?;
    authority.fence = advance(authority.fence)?;
    authority.updated_at = authority.updated_at.max(now);
    if publish.is_some() {
        authority.state = SourceState::Published;
    }
    Ok(())
}

/// Rule — Install the exact replacement delete lease and fence after fresh claim or expired takeover.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_authority_result(old(authority), final(authority), lease, now, result)))]
pub fn claim_authority(
    authority: &mut Authority,
    lease: Lease,
    now: i64,
) -> Result<u64, DocumentError> {
    let holder: &str = &lease.holder;
    let generation = delete_claim(
        authority.state,
        lower_hex(holder.as_bytes(), 64) && lease.until > now,
        match &authority.lease {
            Some(active) => active.until <= now,
            None => false,
        },
        authority.generation,
        authority.delete_generation,
    )?;
    authority.fence = advance(authority.fence)?;
    authority.delete_generation = Some(generation);
    authority.state = SourceState::DeletePending;
    authority.lease = Some(lease);
    Ok(generation)
}

/// Rule — Settle only the exact pending generation and holder, removing its lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settle_authority_result(old(authority), final(authority), generation, holder, result)))]
pub fn settle_authority(
    authority: &mut Authority,
    generation: u64,
    holder: &str,
) -> Result<(), DocumentError> {
    let matches = match &authority.lease {
        Some(lease) => lease.holder.as_str() == holder,
        None => false,
    };
    settlement(
        authority.state,
        authority.delete_generation == Some(generation),
        matches,
    )?;
    authority.fence = advance(authority.fence)?;
    authority.state = SourceState::Settled;
    authority.lease = None;
    Ok(())
}

/// Rule — Reincarnate only after settlement. Advance generation before fence and draw a reservation only after both advances.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires (old(authority).state == SourceState::Settled && old(authority).delete_generation.is_some()
        && old(authority).delete_generation.unwrap() < MAX_SOURCE_GENERATION && old(authority).fence < MAX_SOURCE_GENERATION)
        ==> fresh.requires(()),
    ensures recreate_authority_result(old(authority), final(authority), now, fresh, result)
))]
pub fn recreate_authority<F: FnOnce() -> String>(
    authority: &mut Authority,
    now: i64,
    fresh: F,
) -> Result<(), DocumentError> {
    authority.generation = recreation(authority.state, authority.delete_generation)?;
    authority.fence = advance(authority.fence)?;
    authority.state = SourceState::Reserved;
    authority.delete_generation = None;
    authority.reservation = fresh();
    authority.updated_at = now;
    Ok(())
}

/// Rule — One hour of custody is required for a fresh reclaim, saturating at the earliest stored timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures maturity_result(now, result)))]
pub fn maturity_cutoff(now: i64) -> i64 {
    const AGE_MS: i64 = 60 * 60 * 1000;
    if now < i64::MIN + AGE_MS {
        i64::MIN
    } else {
        now - AGE_MS
    }
}

/// Rule — A fresh candidate has live custody and has reached the age threshold.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures candidate_due_result(state, updated, now, result)))]
pub fn candidate_due(state: SourceState, updated: i64, now: i64) -> bool {
    matches!(state, SourceState::Reserved | SourceState::Published)
        && updated <= maturity_cutoff(now)
}

/// Rule — A reference prevents reclamation. Only a pending delete can skip the maturity check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_eligible_result(state, referenced, updated, now, result)))]
pub fn claim_eligible(state: SourceState, referenced: bool, updated: i64, now: i64) -> bool {
    !referenced && (matches!(state, SourceState::DeletePending) || updated <= maturity_cutoff(now))
}

/// Rule — Accept a deletion acknowledgement only for the claim's exact object, generation and namespace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures acknowledge_delete_result(actual, claim, result)))]
pub fn acknowledge_delete(
    actual: (&str, u64, &str),
    claim: (&str, u64, &str),
) -> Result<(), DocumentError> {
    if actual.0 == claim.0 && actual.1 == claim.1 && actual.2 == claim.2 {
        Ok(())
    } else {
        Err(DocumentError::Conflict)
    }
}

/// Rule — An error frame refuses the receipt first. Otherwise report mismatches in key, length, generation, digest and fence order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures upload_receipt_result(error, actual, expected, fenced, version, result)))]
pub fn upload_receipt(
    error: bool,
    actual: (&str, u64, u64, &str),
    expected: (&str, u64, u64, &str),
    fenced: bool,
    version: u64,
) -> Result<[bool; 5], DocumentError> {
    if error {
        return Err(DocumentError::Corrupt);
    }
    Ok([
        actual.0 != expected.0,
        actual.1 != expected.1,
        actual.2 != expected.2,
        actual.3 != expected.3,
        !receipt_frame(fenced, version),
    ])
}

/// Rule — Without terminal evidence, release requires an affirmative record that the slot was never published.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures releasable_slot_result(published, result)))]
pub fn releasable_slot(published: Option<bool>) -> bool {
    published == Some(false)
}

/// Rule — A ready inventory has consumed its full nonnegative baseline row count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures baseline_imported_result(baseline, next, result)))]
pub fn baseline_imported(baseline: Option<i64>, next: Option<i64>) -> bool {
    match (baseline, next) {
        (Some(total), Some(done)) => total >= 0 && total == done,
        _ => false,
    }
}

/// Rule — Retry a quota body on a transient transaction or duplicate write key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quota_retryable_result(transient, code, result)))]
pub fn quota_retryable(transient: bool, code: Option<i32>) -> bool {
    transient || code == Some(11000)
}

/// Rule — Choose a refresh delay within the last quarter of the nominal retry interval.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_jitter_result(millis, random, result)))]
pub fn retry_jitter(millis: u64, random: u64) -> u64 {
    let spread = millis / 4;
    millis - spread + random % (spread + 1)
}

/// Rule — Only pending deletion has a lease. Pending and settled records retain the bounded successor generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures valid_custody_result(state, generation, deleted, fence, leased, result)))]
pub fn valid_custody(
    state: SourceState,
    generation: u64,
    deleted: Option<u64>,
    fence: u64,
    leased: bool,
) -> bool {
    if !valid_generation(generation)
        || fence == 0
        || (matches!(state, SourceState::DeletePending) != leased)
    {
        return false;
    }
    match state {
        SourceState::DeletePending | SourceState::Settled => {
            generation < MAX_SOURCE_GENERATION && deleted == generation.checked_add(1)
        }
        _ => deleted.is_none(),
    }
}

/// Rule — A registered exact hit takes precedence over search. Hide it if its account is being erased.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_recipient_result(hit, erasing, result)))]
pub fn exact_recipient<T>(hit: T, erasing: bool) -> Option<T> {
    if erasing {
        None
    } else {
        Some(hit)
    }
}

/// Rule — A durable operation key consists only of printable non-space ASCII bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_bytes_result(bytes@, result)))]
pub fn operation_key_bytes(bytes: &[u8]) -> Result<(), DocumentError> {
    if operation_key(bytes.len(), true).is_err() {
        return Err(DocumentError::Invalid);
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant i <= bytes.len(), 1 <= bytes.len() <= 255, printable(bytes@, i as int), decreases bytes.len() - i))]
    while i < bytes.len() {
        if bytes[i] < 33 || bytes[i] > 126 {
            return Err(DocumentError::Invalid);
        }
        i += 1;
    }
    Ok(())
}

/// Rule — The identifier must begin with the complete supplied prefix and end with 32 lowercase hexadecimal bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures id_bytes_result(value@, prefix@, result)))]
pub fn id_bytes(value: &[u8], prefix: &[u8]) -> bool {
    if value.len() < prefix.len() || value.len() - prefix.len() != 32 || !byte_prefix(value, prefix)
    {
        return false;
    }
    lower_hex(&value[prefix.len()..value.len()], 32)
}

/// Rule — Maintenance selects one owner or document directory, whereas object I/O selects one immutable Markdown file.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_path_result(path@, prefix, result)))]
pub fn document_path(path: &[u8], prefix: bool) -> bool {
    if path.len() < 75
        || !byte_prefix(path, b"documents/")
        || !lower_hex(&path[10..74], 64)
        || path[74] != b'/'
    {
        return false;
    }
    if prefix && path.len() == 75 {
        return true;
    }
    if path.len() < 112 || !id_bytes(&path[75..111], b"doc_") || path[111] != b'/' {
        return false;
    }
    if prefix {
        return path.len() == 112;
    }
    path.len() == 179 && lower_hex(&path[112..176], 64) && byte_prefix(&path[176..179], b".md")
}

/// Rule — A document query accepts a valid page, document cursor, bounded text without controls and a known scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures validate_query_result(limit, cursor, query, scope, result)))]
pub fn validate_query(
    limit: u16,
    cursor: Option<&[u8]>,
    query: Option<(usize, bool)>,
    scope: Option<&str>,
) -> Result<(), DocumentError> {
    page_limit(limit)?;
    if let Some(id) = cursor {
        if !id_bytes(id, b"doc_") {
            return Err(DocumentError::Invalid);
        }
    }
    if let Some((bytes, controls)) = query {
        if bytes > 160 || controls {
            return Err(DocumentError::Invalid);
        }
    }
    if let Some(name) = scope {
        if name != "all" && name != "owned" && name != "shared" {
            return Err(DocumentError::Invalid);
        }
    }
    Ok(())
}

/// Rule — Advance by the last raw row on a truncated page, before applying visibility or account standing filters.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures page_cursor_result(rows, limit, result)))]
pub fn page_cursor(rows: usize, limit: usize) -> Result<Option<usize>, DocumentError> {
    if limit == 0 || (rows > limit && rows - limit > 1) {
        Err(DocumentError::Corrupt)
    } else if rows > limit {
        Ok(Some(limit - 1))
    } else {
        Ok(None)
    }
}

/// Rule — Select the first requested immutable revision, defaulting to the current source revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures select_revision_result(revisions@, requested, latest, result)))]
pub fn select_revision(
    revisions: &[StoredRevision],
    requested: Option<u64>,
    latest: u64,
) -> Result<usize, DocumentError> {
    let revision = requested.unwrap_or(latest);
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant i <= revisions.len(), revision == requested.unwrap_or(latest), no_revision(revisions@, revision, i as int), decreases revisions.len() - i))]
    while i < revisions.len() {
        if revisions[i].metadata.revision == revision {
            return Ok(i);
        }
        i += 1;
    }
    Err(DocumentError::NotFound)
}

/// Rule — Only new deletions depend on the rollout gate. A retained receipt must be replayed first.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delete_admission_result(existing, enabled, result)))]
pub fn delete_admission<T>(existing: Option<T>, enabled: bool) -> Result<Option<T>, DocumentError> {
    if existing.is_none() && !enabled {
        Err(DocumentError::Unavailable)
    } else {
        Ok(existing)
    }
}

/// Rule — An old rejected token must never discard a newer credential.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures evict_token_result(cached, rejected, result)))]
pub fn evict_token(cached: Option<u64>, rejected: Option<u64>) -> bool {
    cached.is_some() && cached == rejected
}

/// Rule — Only exact, published authority or a terminal audit with subsequent deletion proves an uncertain commit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures commit_evidence_result(compatible, state, terminal, source, result)))]
pub fn commit_evidence(
    compatible: bool,
    state: SourceState,
    terminal: bool,
    source: bool,
) -> Result<(), DocumentError> {
    if compatible
        && source
        && (matches!(state, SourceState::Published)
            || (terminal && matches!(state, SourceState::DeletePending | SourceState::Settled)))
    {
        Ok(())
    } else {
        Err(DocumentError::Unavailable)
    }
}

/// Rule — A settled source must be uncharged before recreation. Otherwise an exact existing reservation must already be charged.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reservation_action_result(state, source, charged, result)))]
pub fn reservation_action(
    state: SourceState,
    source: bool,
    charged: bool,
) -> Result<bool, DocumentError> {
    let recreate = matches!(state, SourceState::Settled);
    if !source || charged == recreate {
        Err(DocumentError::Corrupt)
    } else {
        Ok(recreate)
    }
}

/// Rule — A missing generation flag disables generation writes. A present value must be Boolean.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures generation_flag_result(present, value, result)))]
pub fn generation_flag(present: bool, value: Option<bool>) -> Result<bool, DocumentError> {
    if !present {
        Ok(false)
    } else {
        value.ok_or(DocumentError::Corrupt)
    }
}

/// Rule — A ledger counter must be a nonnegative stored signed integer.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures counter_result(value, result)))]
pub fn counter(value: Option<i64>) -> Result<u64, DocumentError> {
    match value {
        Some(number) if number >= 0 => Ok(number as u64),
        _ => Err(DocumentError::Corrupt),
    }
}

/// Rule — Inventory activation uses canonical lowercase hyphenated UUID spelling.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activation_id_result(id@, result)))]
pub fn activation_id(id: &[u8]) -> bool {
    id.len() == 36
        && id[8] == b'-'
        && id[13] == b'-'
        && id[18] == b'-'
        && id[23] == b'-'
        && lower_hex(&id[0..8], 8)
        && lower_hex(&id[9..13], 4)
        && lower_hex(&id[14..18], 4)
        && lower_hex(&id[19..23], 4)
        && lower_hex(&id[24..36], 12)
}

/// Rule — A native listing must fit the page and cursor bounds and contain only valid keys in its requested prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures blob_page_result(error, keys@, cursor, prefix@, result)))]
pub fn blob_page(
    error: bool,
    keys: &[String],
    cursor: Option<usize>,
    prefix: &[u8],
) -> Result<(), DocumentError> {
    if error || keys.len() > 256 || cursor.unwrap_or(0) > 4096 {
        return Err(DocumentError::Corrupt);
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant i <= keys.len(), !error, keys.len() <= 256, cursor.unwrap_or(0) <= 4096, valid_keys(keys@, prefix@, i as int), decreases keys.len() - i))]
    while i < keys.len() {
        let key: &str = &keys[i];
        let key = key.as_bytes();
        if !document_path(key, false) || !byte_prefix(key, prefix) {
            return Err(DocumentError::Corrupt);
        }
        i += 1;
    }
    Ok(())
}

/// Rule — A borrowed byte sequence must start with every byte of the supplied prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prefix_result(bytes@, prefix@, result)))]
pub fn byte_prefix(bytes: &[u8], prefix: &[u8]) -> bool {
    if bytes.len() < prefix.len() {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant i <= prefix.len(), bytes.len() >= prefix.len(), is_prefix_to(bytes@, prefix@, i as int), decreases prefix.len() - i))]
    while i < prefix.len() {
        if bytes[i] != prefix[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// Rule — Retain a grant unless it belongs to the subject being revoked.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retain_share_result(share, subject, result)))]
pub fn retain_share(share: &DocumentShare, subject: &str) -> bool {
    share.subject.as_str() != subject
}

/// Rule — Project the authorized right while preserving the metadata exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures project_view_result(metadata, permission, result)))]
pub fn project_view(
    mut metadata: DocumentView,
    permission: Result<DocumentAccess, DocumentError>,
) -> Result<DocumentView, DocumentError> {
    metadata.access = permission?;
    Ok(metadata)
}

/// Rule — A listing validates the metadata and grant count before selecting only owner or direct visibility.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures listing_result(metadata, shares@, subject, valid, result)))]
pub fn listing(
    metadata: DocumentView,
    shares: &[DocumentShare],
    subject: &str,
    valid: bool,
) -> Result<DocumentView, DocumentError> {
    if !valid || shares.len() > MAX_GRANTS {
        return Err(DocumentError::Corrupt);
    }
    let direct = direct_permission(shares, subject);
    let right = access(metadata.owner_subject.as_str() == subject, direct, None);
    project_view(metadata, right)
}

/// Rule — A request to comment needs the comment right in addition to ordinary access.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authorize_access_result(access, comment, result)))]
pub fn authorize_access(
    access: Result<DocumentAccess, DocumentError>,
    comment: bool,
) -> Result<(), DocumentError> {
    let right = access?;
    if comment {
        may_comment(right)
    } else {
        Ok(())
    }
}

/// Rule — Only the exact owner can perform owner operations.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures require_owner_result(owner, subject, result)))]
pub fn require_owner(owner: &str, subject: &str) -> Result<(), DocumentError> {
    if owner == subject {
        Ok(())
    } else {
        Err(DocumentError::NotFound)
    }
}

/// Rule — Release the selected output only on a successful final authority check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures release_result(output, confirmed, result)))]
pub fn release<T>(output: T, confirmed: Result<(), DocumentError>) -> Result<T, DocumentError> {
    confirmed?;
    Ok(output)
}

/// Rule — Stored tombstones must carry the exact document, two digests, consecutive revisions and a valid time.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures validate_tombstone_result(id@, owner@, request@, previous, deleted, time, result)))]
pub fn validate_tombstone(
    id: &[u8],
    owner: &[u8],
    request: &[u8],
    previous: u64,
    deleted: u64,
    time: bool,
) -> Result<(), DocumentError> {
    if id_bytes(id, b"doc_")
        && lower_hex(owner, 64)
        && lower_hex(request, 64)
        && tombstone_revision(previous, deleted)
        && time
    {
        Ok(())
    } else {
        Err(DocumentError::Corrupt)
    }
}

/// Rule — Refund one object and its bytes, and one document only on release of its slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refund_result(release, bytes, result)))]
pub fn refund(release: bool, bytes: u64) -> [i64; 3] {
    [if release { 1 } else { 0 }, bytes as i64, 1]
}

/// Rule — Reconcile only the same owner, exact operation and immutable source.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replay_evidence_result(current, owner, exact, reference, result)))]
pub fn replay_evidence(
    current: &str,
    owner: &str,
    exact: bool,
    reference: bool,
) -> Result<(), DocumentError> {
    if current == owner && exact && reference {
        Ok(())
    } else {
        Err(DocumentError::Unavailable)
    }
}

/// Rule — Decode the owner ledger as document count, retained bytes and retained object count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_counters_result(documents, bytes, objects, result)))]
pub fn owner_counters(
    documents: Option<i64>,
    bytes: Option<i64>,
    objects: Option<i64>,
) -> Result<[u64; 3], DocumentError> {
    Ok([counter(documents)?, counter(bytes)?, counter(objects)?])
}

/// Rule — A published object needs a terminal obligation and no active document before reclamation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures published_reclaim_result(state, active, terminal, result)))]
pub fn published_reclaim(state: SourceState, active: bool, terminal: bool) -> bool {
    !matches!(state, SourceState::Published) || (!active && terminal)
}

/// Rule — Reclamation needs the exact retained source charge.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures required_charge_result(exact, result)))]
pub fn required_charge(exact: bool) -> Result<(), DocumentError> {
    if exact {
        Ok(())
    } else {
        Err(DocumentError::Corrupt)
    }
}

/// Rule — A terminal obligation binds the exact owner, document, activation and inventory.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TerminalIdentity<'a> {
    pub owner: Option<&'a str>,
    pub document: Option<&'a str>,
    pub activation: Option<&'a str>,
    pub inventory: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures terminal_evidence_result(ready, obligation, binding, request, time, revision, result)))]
pub fn terminal_evidence(
    ready: bool,
    obligation: TerminalIdentity<'_>,
    binding: TerminalIdentity<'_>,
    request: bool,
    time: bool,
    revision: Option<i64>,
) -> Result<bool, DocumentError> {
    if ready
        && option_text_equal(obligation.owner, binding.owner)
        && option_text_equal(obligation.document, binding.document)
        && option_text_equal(obligation.activation, binding.activation)
        && option_text_equal(obligation.inventory, binding.inventory)
        && request
        && time
        && counter(revision)? >= 2
    {
        Ok(true)
    } else {
        Err(DocumentError::Corrupt)
    }
}

/// Rule — Optional values match only if both are absent or both contain the same text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures option_text_result(left, right, result)))]
pub fn option_text_equal(left: Option<&str>, right: Option<&str>) -> bool {
    match (left, right) {
        (Some(a), Some(b)) => a == b,
        (None, None) => true,
        _ => false,
    }
}

/// Rule — A slot needs terminal evidence or a recorded absence of publication.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_release_result(terminal, published, result)))]
pub fn slot_release(terminal: bool, published: Option<bool>) -> bool {
    terminal || releasable_slot(published)
}

/// Rule — Generation writes require the configured namespace. Previously bound inventories also require it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_policy_result(configured, stored, bound, result)))]
pub fn binding_policy(configured: bool, stored: bool, bound: bool) -> (bool, bool) {
    let enabled = configured || stored;
    (enabled, enabled || bound)
}

/// Rule — A retained deletion obligation forbids a new source reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures permit_charge_result(deleted, result)))]
pub fn permit_charge(deleted: bool) -> Result<(), DocumentError> {
    if deleted {
        Err(DocumentError::NotFound)
    } else {
        Ok(())
    }
}

/// Rule — An exact charge is reusable. A conflicting stored charge is corrupt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures existing_charge_result(existing, result)))]
pub fn existing_charge(existing: Option<bool>) -> Result<bool, DocumentError> {
    match existing {
        None => Ok(false),
        Some(true) => Ok(true),
        Some(false) => Err(DocumentError::Corrupt),
    }
}

/// Rule — The bounded commit retry includes unknown commit results.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_commit_result(retryable, unknown, result)))]
pub fn retry_commit(retryable: bool, unknown: bool) -> bool {
    retryable || unknown
}

/// Rule — Only the version-one row of the requested kind is valid.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures row_kind_result(version, kind, expected, result)))]
pub fn row_kind(
    version: Option<i64>,
    kind: Option<&str>,
    expected: &str,
) -> Result<(), DocumentError> {
    if version == Some(1) && kind == Some(expected) {
        Ok(())
    } else {
        Err(DocumentError::Corrupt)
    }
}

/// Rule — Preserve the exact source generation and reservation on valid authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures source_fence_result(generation, reservation, result)))]
pub fn source_fence(generation: u64, reservation: String) -> Result<(u64, String), DocumentError> {
    let id: &str = &reservation;
    if valid_generation(generation) && lower_hex(id.as_bytes(), 64) {
        Ok((generation, reservation))
    } else {
        Err(DocumentError::Corrupt)
    }
}

/// Rule — Replay requires the same recorded operation fingerprint.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replay_fingerprint_result(recorded, supplied, result)))]
pub fn replay_fingerprint(recorded: &str, supplied: &str) -> Result<(), DocumentError> {
    mutation_replay(recorded == supplied)
}

/// Rule — Return the exact retained deletion receipt only to the original owner and operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_replay_result(owner, caller, request, key, stored, expected, receipt, result)))]
pub fn deletion_replay<T>(
    owner: &str,
    caller: &str,
    request: &str,
    key: &str,
    stored: u64,
    expected: u64,
    receipt: T,
) -> Result<T, DocumentError> {
    tombstone_replay(owner == caller, request == key, stored == expected)?;
    Ok(receipt)
}

/// Rule — A creation replay returns the exact retained view only to its owner for the same operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_response_result(view, caller, recorded, supplied, result)))]
pub fn creation_response(
    view: DocumentView,
    caller: &str,
    recorded: &str,
    supplied: &str,
) -> Result<DocumentView, DocumentError> {
    replay(view.owner_subject.as_str() == caller, recorded == supplied)?;
    Ok(view)
}

/// Rule — Only a rate-limit response supplies a delay. Preserve subsecond time and cap it to one hour.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_delay_result(status, requested, result)))]
pub fn retry_delay(status: u16, requested: Option<u128>) -> Option<u64> {
    if status != 429 {
        return None;
    }
    Some(requested?.min(3_600_000_000_000) as u64)
}

/// Rule — A usable cached token can trigger early refresh. A cold reader must join a flight or honor the retry deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_action_result(usable, early, flight, ready, result)))]
pub fn refresh_action(
    usable: bool,
    early: bool,
    flight: bool,
    ready: bool,
) -> Result<bool, DocumentError> {
    if flight || (usable && !early) {
        Ok(false)
    } else if ready {
        Ok(true)
    } else if usable {
        Ok(false)
    } else {
        Err(DocumentError::Unavailable)
    }
}

/// Rule — A direct recipient has canonical printable ASCII spelling and is distinct from the caller.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recipient_text_result(subject, caller, result)))]
pub fn recipient_text(subject: &str, caller: &str) -> bool {
    let bytes = subject.as_bytes();
    if subject == caller
        || bytes.is_empty()
        || bytes.len() > 255
        || bytes[0] == 32
        || bytes[bytes.len() - 1] == 32
    {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant i <= bytes.len(), 1 <= bytes.len() <= 255,
        bytes@ == vstd::utf8::encode_utf8(subject@), subject@ != caller@, bytes[0] != 32, bytes[bytes.len() - 1] != 32,
        recipient_printable(bytes@, i as int), decreases bytes.len() - i))]
    while i < bytes.len() {
        if bytes[i] < 32 || bytes[i] > 126 {
            return false;
        }
        i += 1;
    }
    true
}

/// Rule — A source digest and link token each have exactly 64 lowercase hexadecimal bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures digest_bytes_result(value@, result)))]
pub fn digest_bytes(value: &[u8]) -> bool {
    lower_hex(value, 64)
}

/// Rule — A markdown source contains between one byte and one MiB and has no NUL.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures markdown_bytes_result(value@, result)))]
pub fn markdown_bytes(value: &[u8]) -> bool {
    if value.is_empty() || value.len() > MAX_DOCUMENT_BYTES {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant i <= value.len(), 1 <= value.len() <= 1048576,
        no_nul(value@, i as int), decreases value.len() - i))]
    while i < value.len() {
        if value[i] == 0 {
            return false;
        }
        i += 1;
    }
    true
}

/// Rule — A subject uses no Unicode control characters and has between one and 255 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures subject_text_result(value, result)))]
pub fn subject_text(value: &str) -> bool {
    let bytes = value.as_bytes();
    let len = bytes.len();
    if len == 0 || len > 255 {
        return false;
    }
    let mut controls = false;
    #[cfg_attr(verus_keep_ghost, verus_spec(scalars =>
        invariant text_controls(value@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter), controls),
        ensures controls == has_control(value@, value@.len() as int),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter).len()
    ))]
    for scalar in value.chars() {
        controls |= matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}');
    }
    !controls
}

/// Rule — A title is at most 240 bytes, contains a non-whitespace scalar and has no control scalar.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_text_result(value, result)))]
pub fn title_text(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() > 240 {
        return false;
    }
    let mut nonblank = false;
    let mut controls = false;
    #[cfg_attr(verus_keep_ghost, verus_spec(scalars =>
        invariant title_facts(value@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter), nonblank, controls),
        ensures nonblank == has_nonblank(value@, value@.len() as int),
            controls == has_control(value@, value@.len() as int),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter).len()
    ))]
    for scalar in value.chars() {
        nonblank |= !scalar.is_whitespace();
        controls |= matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}');
    }
    nonblank && !controls
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentCapability {
    UseOwnSandboxes,
}

/// Rule — Document operations require a valid subject and the caller's own Sandbox capability.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires authorized.requires((DocumentCapability::UseOwnSandboxes,)),
    ensures document_principal_result(subject, authorized, result)
))]
pub fn document_principal<F: FnOnce(DocumentCapability) -> bool>(
    subject: &str,
    authorized: F,
) -> Result<(), DocumentError> {
    principal(
        subject_text(subject),
        authorized(DocumentCapability::UseOwnSandboxes),
    )
}

/// Rule — A document refund needs no live document, no other charge and a releasable slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_refund_result(active, other, slot, result)))]
pub fn document_refund(active: bool, other: bool, slot: bool) -> bool {
    !active && !other && slot
}

/// Rule — Any mismatch invalidates the receipt after all mismatched fields have been reported.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures accept_upload_result(errors, result)))]
pub fn accept_upload(errors: [bool; 5]) -> Result<(), DocumentError> {
    if errors[0] || errors[1] || errors[2] || errors[3] || errors[4] {
        Err(DocumentError::Corrupt)
    } else {
        Ok(())
    }
}

/// Rule — Only a grant for the specified subject can be removed. The rest of the vector keeps its order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures remove_share_result(old(shares)@, final(shares)@, subject, result)))]
pub fn remove_share(shares: &mut Vec<DocumentShare>, subject: &str) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant i <= shares.len(), shares@ == old(shares)@, no_share(shares@, subject, i as int), decreases shares.len() - i))]
    while i < shares.len() {
        if !retain_share(&shares[i], subject) {
            shares.remove(i);
            return true;
        }
        i += 1;
    }
    false
}

/// Rule — Never return a deletion plan if any retained revision refers to this source key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures references_key_result(rows@, key, result)))]
pub fn references_key(rows: &[StoredRevision], key: &str) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant i <= rows.len(), no_object_key(rows@, key, i as int), decreases rows.len() - i))]
    while i < rows.len() {
        if rows[i].object_key.as_str() == key {
            return true;
        }
        i += 1;
    }
    false
}

/// Rule — Each retained comment names an existing immutable revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures comment_history_result(rows@, comments@, result)))]
pub fn comment_history(rows: &[StoredRevision], comments: &[u64]) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant i <= comments.len(), comment_members(rows@, comments@, i as int), decreases comments.len() - i))]
    while i < comments.len() {
        if select_revision(rows, Some(comments[i]), 0).is_err() {
            return false;
        }
        i += 1;
    }
    true
}

/// Rule — The recorded edit must describe the complete proposed metadata.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures edit_metadata_result(receipt, proposed, result)))]
pub fn edit_metadata(receipt: &DocumentView, proposed: &DocumentView) -> Result<(), DocumentError> {
    let origin = match (&receipt.origin_agent_id, &proposed.origin_agent_id) {
        (Some(a), Some(b)) => a.as_str() == b.as_str(),
        (None, None) => true,
        _ => false,
    };
    if receipt.id.as_str() == proposed.id.as_str()
        && receipt.owner_subject.as_str() == proposed.owner_subject.as_str()
        && receipt.title.as_str() == proposed.title.as_str()
        && receipt.revision == proposed.revision
        && receipt.source_revision == proposed.source_revision
        && receipt.sha256.as_str() == proposed.sha256.as_str()
        && receipt.size_bytes == proposed.size_bytes
        && receipt.created_at.as_str() == proposed.created_at.as_str()
        && receipt.updated_at.as_str() == proposed.updated_at.as_str()
        && origin
        && receipt.access as u8 == proposed.access as u8
    {
        Ok(())
    } else {
        Err(DocumentError::Corrupt)
    }
}

/// Rule — Reconcile the exact creation fingerprint or edit receipt and its outcome revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_evidence_result(creation, edit, revision, result)))]
pub fn operation_evidence(
    creation: (&str, &str),
    edit: Option<(&str, Option<(&str, u64)>)>,
    revision: u64,
) -> bool {
    match edit {
        None => creation.0 == creation.1,
        Some((requested, Some((actual, outcome)))) => requested == actual && outcome == revision,
        _ => false,
    }
}

/// Rule — A matching legacy marker is sufficient only for an unfenced publication.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_marker_result(matches, fenced, result)))]
pub fn legacy_marker(matches: bool, fenced: bool) -> bool {
    matches && !fenced
}

/// Rule — A proved uncertain publication must be replayed, never reported as a new write.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconciled_result(evidence, result)))]
pub fn reconciled(evidence: Result<(), DocumentError>) -> Result<bool, DocumentError> {
    evidence?;
    Ok(false)
}

/// Rule — Recheck every persisted authority field before acting on a selected candidate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures same_authority_result(current, selected, result)))]
pub fn same_authority(current: &Authority, selected: &Authority) -> bool {
    let lease = match (&current.lease, &selected.lease) {
        (Some(left), Some(right)) => {
            left.until == right.until && left.holder.as_str() == right.holder.as_str()
        }
        (None, None) => true,
        _ => false,
    };
    let left = &current.source;
    let right = &selected.source;
    current.state as u8 == selected.state as u8
        && current.generation == selected.generation
        && current.reservation.as_str() == selected.reservation.as_str()
        && current.fence == selected.fence
        && current.delete_generation == selected.delete_generation
        && current.updated_at == selected.updated_at
        && lease
        && left.owner_hash.as_str() == right.owner_hash.as_str()
        && left.document_id.as_str() == right.document_id.as_str()
        && left.sha256.as_str() == right.sha256.as_str()
        && left.bytes == right.bytes
}

/// Rule — A legacy source may be selected only after maturity and with no marker or the exact old marker.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_candidate_result(marker, mature, result)))]
pub fn legacy_candidate(marker: Option<bool>, mature: bool) -> Result<bool, DocumentError> {
    if marker == Some(false) {
        Err(DocumentError::Corrupt)
    } else {
        Ok(mature)
    }
}

/// Rule — Each reclamation lane has its own durable cursor, serial and key prefix.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ScanLane {
    Discovery,
    Effect,
}

impl ScanLane {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scan_fields_result(self, result)))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn fields(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Discovery => (
                "reclamation_scan_after",
                "reclamation_scan_serial",
                "object:",
            ),
            Self::Effect => (
                "reclamation_effect_after",
                "reclamation_effect_serial",
                "source_commit:",
            ),
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scan_label_result(self, result)))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn label(self) -> &'static str {
        match self {
            Self::Discovery => "discovery",
            Self::Effect => "effect",
        }
    }
}

pub mod grants;
pub use grants::{grant_views, revoke_grants};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentComment {
    pub id: String,
    pub author_subject: String,
    pub body: String,
    pub document_revision: u64,
    pub created_at: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone)]
pub struct DocumentMutation {
    pub document: DocumentView,
    pub comment: Option<DocumentComment>,
    pub link: Option<DocumentLink>,
}

/// Rule — Return the stored mutation with only its current access right substituted.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replay_outcome_result(outcome, current, result)))]
pub fn replay_outcome(
    mut outcome: DocumentMutation,
    current: Result<DocumentAccess, DocumentError>,
) -> Result<DocumentMutation, DocumentError> {
    outcome.document.access = current?;
    Ok(outcome)
}

/// Rule — Choose the first exact direct and token grants. A document owner always has the owner right.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures current_access_result(owner, caller, shares@, links@, token, result)))]
pub fn current_access(
    owner: &str,
    caller: &str,
    shares: &[DocumentShare],
    links: &[StoredLink],
    token: Option<&str>,
) -> Result<DocumentAccess, DocumentError> {
    if owner == caller {
        return access(true, None, None);
    }
    let direct = direct_permission(shares, caller);
    let linked = match token {
        Some(digest) => linked_permission(links, digest),
        None => None,
    };
    access(false, direct, linked)
}

/// Rule — Check listing identity, ownership, title and grant bounds before selecting a direct right.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures listing_view_result(metadata, shares@, subject, result)))]
pub fn listing_view(
    metadata: DocumentView,
    shares: &[DocumentShare],
    subject: &str,
) -> Result<DocumentView, DocumentError> {
    let id: &str = &metadata.id;
    let valid = id_bytes(id.as_bytes(), b"doc_")
        && subject_text(&metadata.owner_subject)
        && title_text(&metadata.title);
    listing(metadata, shares, subject, valid)
}

/// Rule — An authenticated runtime must still be the same requester with the exact recorded owner and author.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_authority_result(unchanged, owner, agent, attribution, result)))]
pub fn runtime_authority(
    unchanged: bool,
    owner: &str,
    agent: &str,
    attribution: Option<(&str, Option<&str>)>,
) -> Result<(), DocumentError> {
    let recorded = if let Some((subject, author)) = attribution {
        Some((owner == subject, option_text_equal(author, Some(agent))))
    } else {
        None
    };
    publication(unchanged, recorded)
}

/// Rule — A grant needs a valid non-owner subject, a fresh account and current registration.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grant_admission_result(caller, subject, erasing, registered, result)))]
pub fn grant_admission(
    caller: &str,
    subject: &str,
    erasing: bool,
    registered: bool,
) -> Result<(), DocumentError> {
    recipient_admission(recipient_text(subject, caller), erasing, registered)
}

/// Rule — Check the exact non-owner subject before requesting its account standing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grant_subject_result(caller, subject, result)))]
pub fn grant_subject(caller: &str, subject: &str) -> Result<(), DocumentError> {
    if recipient_text(subject, caller) {
        Ok(())
    } else {
        Err(DocumentError::InvalidShareRecipient)
    }
}

/// Rule — An observed erasure prevents the directory lookup and the transactional grant write.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grant_recipient_standing_result(erasing, result)))]
pub fn grant_recipient_standing(erasing: bool) -> Result<(), DocumentError> {
    if erasing {
        Err(DocumentError::ShareRecipientUnavailable)
    } else {
        Ok(())
    }
}

/// Rule — Decode a stored document as live only if the tombstone decoder reports absence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures live_document_row_result(tombstone, result)))]
pub fn live_document_row<T>(
    tombstone: Result<Option<T>, DocumentError>,
) -> Result<bool, DocumentError> {
    Ok(tombstone?.is_none())
}

/// Rule — An exact directory hit settles the selection, even when account erasure hides the hit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recipient_selection_result(hit, erasing, result)))]
pub fn recipient_selection<T>(hit: Option<T>, erasing: bool) -> Option<Option<T>> {
    let user = hit?;
    Some(exact_recipient(user, erasing))
}

/// Rule — Validate every grant, excluding the owner and duplicate recipients.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grant_set_result(shares@, owner, result)))]
pub fn grant_set(shares: &[DocumentShare], owner: &str) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant i <= shares.len(), valid_grant_prefix(shares@, owner, i as int), decreases shares.len()-i))]
    while i < shares.len() {
        let subject = shares[i].subject.as_str();
        if !subject_text(subject) || subject == owner || !is_new_grant(shares, i) {
            return false;
        }
        i += 1;
    }
    true
}

/// Rule — Only the first 50 or fewer requested entries can be exposed. Use the final raw entry before filtering.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures raw_page_result(ids@, limit, result)))]
pub fn raw_page<'a>(ids: &'a [&'a str], limit: usize) -> Result<Option<&'a str>, DocumentError> {
    match page_cursor(ids.len(), limit)? {
        None => Ok(None),
        Some(index) => Ok(Some(ids[index])),
    }
}

/// Rule — A grant has no earlier row for the same subject.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires at < shares.len(), ensures new_grant_result(shares@, at, result)))]
pub fn is_new_grant(shares: &[DocumentShare], at: usize) -> bool {
    let subject = shares[at].subject.as_str();
    let mut j = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant j <= at < shares.len(), subject@ == shares[at as int].subject@, no_share(shares@,subject,j as int), decreases at-j))]
    while j < at {
        if shares[j].subject.as_str() == subject {
            return false;
        }
        j += 1;
    }
    true
}

/// Rule — A reservation names exactly one valid owner, document and immutable digest with nonzero bounded bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checked_source_result(*source, result)))]
pub fn checked_source(source: &DocumentSourceReservation) -> Result<(), DocumentError> {
    let owner: &str = &source.owner_hash;
    let document: &str = &source.document_id;
    let digest: &str = &source.sha256;
    reservation(
        digest_bytes(owner.as_bytes()),
        id_bytes(document.as_bytes(), b"doc_"),
        digest_bytes(digest.as_bytes()),
        source.bytes,
    )
}

/// Rule — Check ordinary receipt capacity before measuring serialized bytes. Only an enabled revocation bypasses both checks.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures write_budget_result(enabled, revocation, receipts, result)))]
pub fn write_budget(
    enabled: bool,
    revocation: bool,
    receipts: usize,
) -> Result<bool, DocumentError> {
    if enabled && revocation {
        return Ok(false);
    }
    if receipts > MAX_RECEIPTS {
        return Err(DocumentError::Capacity);
    }
    Ok(true)
}

/// Rule — A comment needs at least one non-whitespace scalar, no NUL and at most 8192 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checked_comment_result(value, result)))]
pub fn checked_comment(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() > 8192 {
        return false;
    }
    let mut nonblank = false;
    let mut nul = false;
    #[cfg_attr(verus_keep_ghost, verus_spec(scalars =>
        invariant comment_facts(value@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter), nonblank, nul),
        ensures nonblank == has_nonblank(value@, value@.len() as int), nul == value@.contains('\0'),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter).len()
    ))]
    for scalar in value.chars() {
        nonblank |= !scalar.is_whitespace();
        nul |= scalar == '\0';
    }
    nonblank && !nul
}

/// Rule — Apply the default page size, exact cursor grammar, text bounds and scope to the original query.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checked_query_result(limit, cursor, text, scope, result)))]
pub fn checked_query(
    limit: Option<u16>,
    cursor: Option<&str>,
    text: Option<&str>,
    scope: Option<&str>,
) -> Result<(), DocumentError> {
    let mut controls = false;
    let mut query = None;
    if let Some(value) = text {
        #[cfg_attr(verus_keep_ghost, verus_spec(scalars =>
            invariant text_controls(value@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter), controls),
            ensures controls == has_control(value@, value@.len() as int),
            decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter).len()
        ))]
        for scalar in value.chars() {
            controls |= matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}');
        }
        let bytes = value.as_bytes();
        query = Some((bytes.len(), controls));
    }
    validate_query(
        limit.unwrap_or(25),
        match cursor {
            Some(id) => Some(id.as_bytes()),
            None => None,
        },
        query,
        scope,
    )
}

/// Rule — Only a complete version-one ready activation with canonical inventory, identifier and counters can charge.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checked_activation_result(version, kind, phase, inventory, activation, baseline, next, result)))]
pub fn checked_activation(
    version: Option<i64>,
    kind: Option<&str>,
    phase: Option<&str>,
    inventory: Option<&str>,
    activation: Option<&str>,
    baseline: Option<i64>,
    next: Option<i64>,
) -> bool {
    row_kind(version, kind, "activation").is_ok()
        && option_text_equal(phase, Some("ready"))
        && match inventory {
            Some(value) => digest_bytes(value.as_bytes()),
            None => false,
        }
        && match activation {
            Some(value) => activation_id(value.as_bytes()),
            None => false,
        }
        && baseline_imported(baseline, next)
}

/// Rule — Only a version-one owner row can contribute documents, bytes and objects in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checked_usage_result(version, kind, documents, bytes, objects, result)))]
pub fn checked_usage(
    version: Option<i64>,
    kind: Option<&str>,
    documents: Option<i64>,
    bytes: Option<i64>,
    objects: Option<i64>,
) -> Result<[u64; 3], DocumentError> {
    row_kind(version, kind, "owner")?;
    owner_counters(documents, bytes, objects)
}

/// Rule — Keep only distinct canonical recipients with no erasure in progress.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fuzzy_recipient_result(caller, subject, erasing, result)))]
pub fn fuzzy_recipient(caller: &str, subject: &str, erasing: bool) -> bool {
    recipient_text(subject, caller) && !erasing
}

/// Rule — Keep the original grant unchanged when the optional directory name is missing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grant_view_result(grant, display_name, result)))]
pub fn grant_view(grant: DocumentShare, display_name: Option<String>) -> DocumentShareView {
    DocumentShareView {
        subject: grant.subject,
        permission: grant.permission,
        display_name,
    }
}

/// Rule — An oversized bucket page retains 256 keys and resumes after the last retained key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bucket_cursor_result(keys@, result)))]
pub fn bucket_cursor(keys: &[String]) -> Option<&str> {
    if keys.len() > 256 {
        Some(keys[255].as_str())
    } else {
        None
    }
}

/// Rule — Ignore keys outside the prefix and fail closed on malformed keys inside it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bucket_key_result(key@, prefix@, result)))]
pub fn bucket_key(key: &[u8], prefix: &[u8]) -> Result<bool, DocumentError> {
    if !byte_prefix(key, prefix) {
        return Ok(false);
    }
    if !document_path(key, false) {
        return Err(DocumentError::Corrupt);
    }
    Ok(true)
}

/// Rule — Update only the first matching recipient, or append the exact new grant if capacity permits.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures store_grant_result(old(shares)@, final(shares)@, subject, permission, result)))]
pub fn store_grant(
    shares: &mut Vec<DocumentShare>,
    subject: String,
    permission: DocumentPermission,
) -> Result<(), DocumentError> {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant i <= shares.len(), shares@ == old(shares)@, no_grant(shares@, subject@, i as int), decreases shares.len() - i))]
    while i < shares.len() {
        if shares[i].subject.as_str() == subject.as_str() {
            shares[i].permission = permission;
            return Ok(());
        }
        i += 1;
    }
    grant(shares.len(), false)?;
    shares.push(DocumentShare {
        subject,
        permission,
    });
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentShareView {
    pub subject: String,
    pub permission: DocumentPermission,
    pub display_name: Option<String>,
}

/// Rule — All retained links and comments must be unique within their own collection.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unique_ids_result(ids@, result)))]
pub fn unique_ids(ids: &[&str]) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant i <= ids.len(), distinct_ids(ids@, i as int), decreases ids.len() - i))]
    while i < ids.len() {
        let mut j = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(invariant j <= i < ids.len(), distinct_ids(ids@, i as int), no_id(ids@, ids@[i as int], j as int), decreases i-j))]
        while j < i {
            if ids[i] == ids[j] {
                return false;
            }
            j += 1;
        }
        i += 1;
    }
    true
}

/// Rule — The last revision must carry the live source revision, title, digest and byte count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures latest_source_result(live, last, result)))]
pub fn latest_source(live: &DocumentView, last: &DocumentRevision) -> bool {
    last_revision(
        live.source_revision,
        last.revision,
        live.title.as_str() == last.title.as_str(),
        live.sha256.as_str() == last.sha256.as_str(),
        live.size_bytes == last.size_bytes,
    )
}

/// Rule — An attributed runtime author needs a valid agent ID and the same metadata origin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_origin_result(runtime, origin, result)))]
pub fn stored_origin(runtime: Option<&str>, origin: Option<&str>) -> bool {
    if let Some(author) = runtime {
        id_bytes(author.as_bytes(), b"agt_") && option_text_equal(origin, Some(author))
    } else {
        true
    }
}

/// Rule — Each immutable revision increases within the current history and has valid content, author, title and storage key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_entry_result(entry, previous, current, expected_key, result)))]
pub fn stored_entry(
    entry: &StoredRevision,
    previous: u64,
    current: u64,
    expected_key: &str,
) -> bool {
    let metadata = &entry.metadata;
    let hash = metadata.sha256.as_str();
    ordered_revision(previous, metadata.revision, current)
        && digest_bytes(hash.as_bytes())
        && metadata.size_bytes > 0
        && metadata.size_bytes <= MAX_DOCUMENT_BYTES as u64
        && title_text(&metadata.title)
        && subject_text(&metadata.author_subject)
        && entry.object_key.as_str() == expected_key
}

/// Rule — A claim requires a current, mature and unreferenced authority. Published sources additionally require terminal evidence and no active document.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_veto_result(authority, active, terminal, referenced, now, result)))]
pub fn claim_veto(
    authority: &Authority,
    active: bool,
    terminal: bool,
    referenced: bool,
    now: i64,
) -> bool {
    published_reclaim(authority.state, active, terminal)
        && claim_eligible(authority.state, referenced, authority.updated_at, now)
}

/// Rule — Recognize the four durable source states and reject unknown tags.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures state_from_tag_result(tag, result)))]
pub fn state_from_tag(tag: &str) -> Result<SourceState, DocumentError> {
    if tag == "reserved" {
        Ok(SourceState::Reserved)
    } else if tag == "published" {
        Ok(SourceState::Published)
    } else if tag == "delete_pending" {
        Ok(SourceState::DeletePending)
    } else if tag == "settled" {
        Ok(SourceState::Settled)
    } else {
        Err(DocumentError::Corrupt)
    }
}

/// Rule — Write the original state label for every persisted authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures state_tag_result(state, result)))]
pub fn state_tag(state: SourceState) -> &'static str {
    match state {
        SourceState::Reserved => "reserved",
        SourceState::Published => "published",
        SourceState::DeletePending => "delete_pending",
        SourceState::Settled => "settled",
    }
}

/// Rule — An initial row binds its exact source, reservation and clock to generation and fence one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_authority_result(source, published, reservation, now, result)))]
pub fn initial_authority(
    source: DocumentSourceReservation,
    published: bool,
    reservation: String,
    now: i64,
) -> Authority {
    Authority {
        source,
        state: if published {
            SourceState::Published
        } else {
            SourceState::Reserved
        },
        generation: 1,
        reservation,
        fence: 1,
        delete_generation: None,
        updated_at: now,
        lease: None,
    }
}

/// Rule — A selected current authority must match all four fields of its charged source before testing age and state.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures current_candidate_result(authority, source, now, result)))]
pub fn current_candidate(
    authority: &Authority,
    source: &DocumentSourceReservation,
    now: i64,
) -> Result<bool, DocumentError> {
    if authority.source.owner_hash.as_str() != source.owner_hash.as_str()
        || authority.source.document_id.as_str() != source.document_id.as_str()
        || authority.source.sha256.as_str() != source.sha256.as_str()
        || authority.source.bytes != source.bytes
    {
        return Err(DocumentError::Corrupt);
    }
    Ok(candidate_due(authority.state, authority.updated_at, now))
}

/// Rule — A bucket continuation admits only keys strictly after the supplied cursor, in byte order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures after_cursor_result(key@, cursor@, result)))]
pub fn after_cursor(key: &[u8], cursor: &[u8]) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant i <= key.len(), i <= cursor.len(), is_prefix_to(key@, cursor@, i as int), decreases key.len()-i))]
    while i < key.len() && i < cursor.len() {
        if key[i] != cursor[i] {
            return key[i] > cursor[i];
        }
        i += 1;
    }
    key.len() > cursor.len()
}

/// Rule — Preserve each stable human-readable document error message.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures error_text_result(error, result)))]
pub fn error_text(error: DocumentError) -> &'static str {
    match error {
        DocumentError::AccountDeletionInProgress => "account deletion is in progress",
        DocumentError::ShareRecipientUnavailable => "share recipient is unavailable",
        DocumentError::InvalidShareRecipient => {
            "Choose a CMA user with a valid recipient identifier"
        }
        DocumentError::RecipientDirectoryUnavailable => {
            "Recipient lookup is temporarily unavailable. Try again."
        }
        DocumentError::Invalid => "Document request is invalid",
        DocumentError::SourceTooLarge => "Document request is invalid",
        DocumentError::NotFound => "Document is unavailable to this caller",
        DocumentError::Conflict => "Document revision changed",
        DocumentError::IdempotencyConflict => "Idempotency key identifies another request",
        DocumentError::Capacity => "Document capacity reached",
        DocumentError::QuotaExceeded(_) => "Document capacity reached",
        DocumentError::Unavailable => "Document storage is unavailable",
        DocumentError::Corrupt => "Document integrity verification failed",
    }
}

/// Rule — An inventory has one row for every distinct object, document and owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires objects <= 100000, documents <= 100000, owners <= 100000, ensures inventory_rows_result(objects, documents, owners, result)))]
pub fn inventory_rows(objects: usize, documents: usize, owners: usize) -> usize {
    objects + documents + owners
}

/// Rule — Keep an optional candidate or an error from one accounting row, with the original key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures accounting_evidence_result(key, input, result)))]
pub fn accounting_evidence<T>(
    key: String,
    input: Result<Option<T>, DocumentError>,
) -> (String, Option<T>, Option<DocumentError>) {
    match input {
        Ok(candidate) => (key, candidate, None),
        Err(error) => (key, None, Some(error)),
    }
}

/// Rule — A missing directory refuses lookup with the directory-specific unavailable error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures directory_port_result(port, result)))]
pub fn directory_port<T>(port: Option<T>) -> Result<T, DocumentError> {
    match port {
        Some(value) => Ok(value),
        None => Err(DocumentError::RecipientDirectoryUnavailable),
    }
}

/// Rule — Refuse a full or duplicate link set, otherwise append exactly one link for the original token digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures store_link_result(old(links)@, final(links)@, token, metadata, result)))]
pub fn store_link(
    links: &mut Vec<StoredLink>,
    token: String,
    metadata: DocumentLink,
) -> Result<(), DocumentError> {
    add_link(links.len(), linked_permission(links, &token).is_some())?;
    links.push(StoredLink {
        metadata,
        token_sha256: token,
    });
    Ok(())
}

/// Rule — Append one comment for the requested or latest source revision, respecting the count before checking membership.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures store_comment_result(old(comments)@, final(comments)@, rows@, requested, latest, value, result)))]
pub fn store_comment(
    comments: &mut Vec<DocumentComment>,
    rows: &[StoredRevision],
    requested: Option<u64>,
    latest: u64,
    value: DocumentComment,
) -> Result<(), DocumentError> {
    let revision = requested.unwrap_or(latest);
    let document_revision = comment_target(
        comments.len(),
        requested,
        latest,
        select_revision(rows, Some(revision), latest).is_ok(),
    )?;
    comments.push(DocumentComment {
        document_revision,
        ..value
    });
    Ok(())
}

/// Rule — Append only the next stored entry and bind its version, title, digest, length and timestamps to the updated view.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures record_revision_result(old(rows)@, final(rows)@, old(metadata), final(metadata), object_key, author_subject, result)))]
pub fn record_revision(
    rows: &mut Vec<StoredRevision>,
    metadata: &mut DocumentView,
    object_key: String,
    author_subject: String,
) -> Result<(), DocumentError> {
    append_revision(rows.len())?;
    metadata.source_revision = metadata.revision;
    rows.push(StoredRevision {
        object_key,
        metadata: DocumentRevision {
            revision: metadata.revision,
            title: metadata.title.clone(),
            sha256: metadata.sha256.clone(),
            size_bytes: metadata.size_bytes,
            created_at: metadata.updated_at.clone(),
            author_subject,
        },
    });
    Ok(())
}

/// Rule — Allow removal only of a present comment by the document owner or the first matching comment author.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures comment_removal_result(comments@, id, owner, caller, result)))]
pub fn comment_removal(
    comments: &[DocumentComment],
    id: &str,
    owner: &str,
    caller: &str,
) -> Result<(), DocumentError> {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant i <= comments.len(), no_comment(comments@, id, i as int), decreases comments.len()-i))]
    while i < comments.len() {
        if comments[i].id.as_str() == id {
            return may_remove_comment(
                owner == caller,
                comments[i].author_subject.as_str() == caller,
            );
        }
        i += 1;
    }
    Err(DocumentError::NotFound)
}

/// Rule — A reconciled authority must match the charged source and the exact admitted generation and reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_custody_result(authority, source, fence, terminal, result)))]
pub fn publication_custody(
    authority: &Authority,
    source: &DocumentSourceReservation,
    fence: Option<(u64, &str)>,
    terminal: bool,
) -> Result<(), DocumentError> {
    let compatible = if let Some((generation, reservation)) = fence {
        authority.generation == generation && authority.reservation.as_str() == reservation
    } else {
        authority.generation == 1
    };
    let actual = &authority.source;
    let same = actual.owner_hash.as_str() == source.owner_hash.as_str()
        && actual.document_id.as_str() == source.document_id.as_str()
        && actual.sha256.as_str() == source.sha256.as_str()
        && actual.bytes == source.bytes;
    commit_evidence(compatible, authority.state, terminal, same)
}

/// Rule — The exact source key must be absent from the current document's immutable history before claiming it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_target_result(authority, live, terminal, key, now, result)))]
pub fn claim_target(
    authority: &Authority,
    live: Option<&[StoredRevision]>,
    terminal: bool,
    key: &str,
    now: i64,
) -> bool {
    let referenced = match live {
        Some(rows) => references_key(rows, key),
        None => false,
    };
    claim_veto(authority, live.is_some(), terminal, referenced, now)
}

/// Rule — Reclamation may proceed only when the owner update matches exactly one row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_fenced_result(matches, result)))]
pub fn owner_fenced(matches: u64) -> Result<(), DocumentError> {
    if matches == 1 {
        Ok(())
    } else {
        Err(DocumentError::Corrupt)
    }
}

/// Rule — A reservation is returned only after the exact authority CAS matches one row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reservation_written_result(authority, matches, result)))]
pub fn reservation_written(authority: Authority, matches: u64) -> Result<Authority, DocumentError> {
    if matches == 1 {
        Ok(authority)
    } else {
        Err(DocumentError::Unavailable)
    }
}

/// Rule — Upgrade only charged exact legacy markers, with optional generation writes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_reservation_result(marker, charged, enabled, result)))]
pub fn legacy_reservation(
    marker: Option<bool>,
    charged: bool,
    enabled: bool,
) -> Result<Option<bool>, DocumentError> {
    if let Some(exact) = marker {
        if !exact || !charged {
            return Err(DocumentError::Corrupt);
        }
        if enabled {
            return Ok(Some(true));
        }
    } else if enabled {
        return Ok(Some(false));
    }
    Ok(None)
}

/// Rule — The default blob port accepts only generation one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_blob_write_result(generation, result)))]
pub fn legacy_blob_write(generation: u64) -> Result<(), DocumentError> {
    if generation == 1 {
        Ok(())
    } else {
        Err(DocumentError::Unavailable)
    }
}

/// Rule — HTTP success confirms deletion or absence only for the documented status codes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delete_http_status_result(status, result)))]
pub fn delete_http_status(status: u16) -> Option<bool> {
    match status {
        200 | 204 => Some(true),
        404 => Some(false),
        _ => None,
    }
}
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimRow {
    Current,
    Legacy { present: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimWrite {
    ReplaceCurrent,
    UpgradeLegacy,
    Insert,
}

/// Rule — Only an exactly fenced owner may claim. Replace a current row, upgrade a legacy marker or insert an absent row. Return the lease generation and holder.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_plan_result(old(authority), final(authority), matches, row, holder, now, result)))]
pub fn claim_plan(
    authority: &mut Authority,
    matches: u64,
    row: ClaimRow,
    holder: String,
    now: i64,
) -> Result<(ClaimWrite, u64, String), DocumentError> {
    owner_fenced(matches)?;
    let until = if now > i64::MAX - 90_000 {
        i64::MAX
    } else {
        now + 90_000
    };
    let lease = Lease {
        holder: holder.clone(),
        until,
    };
    let generation = claim_authority(authority, lease, now)?;
    let write = match row {
        ClaimRow::Current => ClaimWrite::ReplaceCurrent,
        ClaimRow::Legacy { present: true } => ClaimWrite::UpgradeLegacy,
        ClaimRow::Legacy { present: false } => ClaimWrite::Insert,
    };
    Ok((write, generation, holder))
}

/// Rule — Reject invalid caller authority before account status, then reject an invalid document identifier before a store lookup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures caller_gate_result(principal, standing, id, result)))]
pub fn caller_gate(
    principal: Result<(), DocumentError>,
    standing: Result<(), DocumentError>,
    id: &str,
) -> Result<(), DocumentError> {
    principal?;
    standing?;
    if !id_bytes(id.as_bytes(), b"doc_") {
        return Err(DocumentError::NotFound);
    }
    Ok(())
}

/// Rule — Release only the projected result when both the current document and the current runtime identity still authorize it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fresh_delivery_result(output, authorized, guard, result)))]
pub fn fresh_delivery<T>(
    output: T,
    authorized: Result<(), DocumentError>,
    guard: Result<(), DocumentError>,
) -> Result<T, DocumentError> {
    authorized?;
    release(output, guard)
}

/// Rule — Only a CAS loss permits a retry. Return the exact applied result or preserve the driver error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mutation_outcome_result(attempt, stored, outcome, result)))]
pub fn mutation_outcome<T>(
    attempt: usize,
    stored: Result<bool, DocumentError>,
    outcome: T,
) -> Result<Option<T>, DocumentError> {
    if stored? {
        return Ok(Some(outcome));
    }
    if attempt >= 3 {
        return Err(DocumentError::Conflict);
    }
    Ok(None)
}

/// Rule — A successful delete returns the original receipt. Only a lost CAS permits loading the retained receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delete_outcome_result(stored, receipt, result)))]
pub fn delete_outcome<T>(
    stored: Result<bool, DocumentError>,
    receipt: T,
) -> Result<Option<T>, DocumentError> {
    if stored? {
        Ok(Some(receipt))
    } else {
        Ok(None)
    }
}

/// Rule — Accounts being erased cannot authorize documents. Preserve a standing port refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures standing_result(erasing, result)))]
pub fn standing(erasing: Result<bool, DocumentError>) -> Result<(), DocumentError> {
    if erasing? {
        Err(DocumentError::AccountDeletionInProgress)
    } else {
        Ok(())
    }
}

/// Rule — Hide erased or inaccessible listings and propagate any other failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures visible_listing_result(erasing, view, result)))]
pub fn visible_listing(
    erasing: bool,
    view: Result<DocumentView, DocumentError>,
) -> Result<Option<DocumentView>, DocumentError> {
    if erasing {
        return Ok(None);
    }
    match view {
        Err(DocumentError::NotFound) => Ok(None),
        Err(error) => Err(error),
        Ok(item) => Ok(Some(item)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StandingProbe<T> {
    Unconfigured,
    Cached(T),
    Authoritative(T),
}

/// Rule — Request fresh standing when required, using the supplied port for either lookup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures standing_probe_result(port, fresh, result)))]
pub fn standing_probe<T>(port: Option<T>, fresh: bool) -> StandingProbe<T> {
    match port {
        None => StandingProbe::Unconfigured,
        Some(port) if fresh => StandingProbe::Authoritative(port),
        Some(port) => StandingProbe::Cached(port),
    }
}

/// Rule — Require an exact namespace whenever generation writes are enabled or an existing namespace is bound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures namespace_gate_result(enabled, bound, stored, requested, result)))]
pub fn namespace_gate(
    enabled: bool,
    bound: bool,
    stored: Option<&str>,
    requested: Option<&str>,
) -> Result<(), DocumentError> {
    if enabled || bound {
        let Some(value) = requested else {
            return Err(DocumentError::Unavailable);
        };
        if !digest_bytes(value.as_bytes()) || !option_text_equal(stored, Some(value)) {
            return Err(DocumentError::Unavailable);
        }
    }
    Ok(())
}

/// Rule — Corrupt aggregate fields win before a refused or oversized serialization.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reader_priority_result(validated, measured, grants, links, result)))]
pub fn reader_priority(
    validated: Result<(), DocumentError>,
    measured: Result<usize, DocumentError>,
    grants: usize,
    links: usize,
) -> Result<(), DocumentError> {
    validated?;
    if metadata_fits(grants, links, measured?) {
        Ok(())
    } else {
        Err(DocumentError::Capacity)
    }
}

mod creation_custody;
pub use creation_custody::{
    charge_parts, charge_row, creation_admission, creation_inserted, creation_readback,
    deletion_obligation, deletion_revision_bound, deletion_writer, document_insert,
    document_replace, quota_tombstone, quota_tombstone_owner, reclaim_slot_state,
    transaction_insert_miss,
};
mod baseline_review;
pub use baseline_review::{
    baseline_activation_identity, baseline_activation_phase, baseline_activation_write,
    baseline_accounting, baseline_checkpoint, baseline_cli_status, baseline_duplicate, baseline_empty_ledger,
    baseline_history, baseline_owner_delta, baseline_reference_identity,
    baseline_reference_required, baseline_resume, baseline_row_count, baseline_row_readback,
    baseline_scan, baseline_source, inventory_binding, inventory_install, manifest_admission,
    manifest_length, BaselineAccounting, BaselineCliStatus, InventoryInstall, MAX_BASELINE_OBJECTS, MAX_MANIFEST_BYTES,
};
#[cfg(verus_keep_ghost)]
pub use baseline_review::baseline_prefix;
mod binding_review;
pub use binding_review::{
    bind_activation, binding_readback, reclamation_readiness, require_generations, verify_binding,
    NamespaceBinding,
};
mod reclamation_review;
pub use reclamation_review::{
    reclamation_delete, reclamation_effect_progress, reclamation_entry, reclamation_last,
    reclamation_step, ReclamationDelete, ReclamationStep,
};
mod mongo_listing_review;
pub use mongo_listing_review::{
    indexed_listing, indexed_listing_identity, indexed_listing_query, listing_search,
    IndexedListing, IndexedListingQuery,
};
mod transport_review;
pub use transport_review::{
    maintenance_admission, object_route, storage_announced_length, storage_get_jitter,
    storage_retry_status, storage_retry_transport, storage_scope, token_failed_refresh,
    token_next_generation, token_refresh_outcome, upload_digest_suffix, ObjectRoute, TokenRefresh,
};
mod storage_effects;
pub use storage_effects::{
    bucket_page, bucket_reply, fenced_delete_status, jitter_millis, legacy_attempts,
    retry_date_nanos, retry_field, storage_cache_decision, storage_deadline, storage_http_outcome,
    storage_http_success, storage_transport, RetryField, StorageHttpOutcome, StorageTransport,
};
mod adapter_admission;
pub use adapter_admission::{
    fenced_delete_request, maintenance_listing_request, storage_binding_request,
    storage_upload_admission, stored_inventory_binding,
};
mod custody_policy;
pub use custody_policy::{
    reclaim_document_plan, require_reclaim_terminal, upload_source_admission, ReclaimDocument,
    ReclaimDocumentPlan,
};

mod store_policy;
pub use store_policy::{
    deletion_audit_identity, require_delete_transaction, uses_source_transaction,
};

mod transactions;
pub mod mongo_write;
pub mod mongo_quota;
pub mod mongo_records;
pub use transactions::{
    authority_replaced, commit_action, deletion_slot, document_debit, enable_generations,
    publication_cas, settlement_binding, CommitAction, CommitState, SettlementBinding,
    UncertainCommit,
};

mod reconciliation;
pub use reconciliation::{
    confirm_deletion_marker, deletion_obligation_fields, deletion_owner_lookup,
    deletion_owner_readback, tombstone_snapshot, DeletionActivation, DeletionMarkerCheck,
    DeletionObligationFields, TombstoneSnapshot,
};
mod http;
pub use http::{
    credential_replay, native_list_action, storage_write_access, transport_retry_available,
    transport_retry_budget, CredentialReplay, NativeListAction,
};

mod document_effects;
pub use document_effects::{
    comment_cursor, deletion_id, deletion_owner_read, document_creation_input, document_key_order,
    document_source_digest, edit_source, exact_recipient_query, exact_recipient_standing,
    fuzzy_recipient_standing, initial_document, mutation_payload, prior_source_key, quota_port,
    quota_receipt_request, recipient_lookup, requester_still_current, required_tombstone,
    runtime_creation_subject, runtime_request_authority, share_display,
    stored_document_collections, stored_document_metadata, DocumentRequesterEvidence,
    InitialDocument, StoredDocumentCollections,
};

mod edit;
pub use edit::{receipt_write, update_title};

mod paging;
pub use paging::{comment_page, revision_page};
#[cfg(verus_keep_ghost)]
include!("rules/page_rules_spec.rs");

mod bucket;
pub use bucket::bucket_retention;
mod projection;
pub use projection::ordered_results;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditAction<'a> {
    Replay,
    CheckRecipient(&'a str),
    Apply,
}

/// Rule — The first failed runtime check wins. A matching receipt replays without any new recipient lookup. Only a fresh grant requires a recipient check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures edit_action_result(command, checked, existing, requested, result)))]
pub fn edit_action<'a>(
    command: &'a Command,
    checked: Result<(), DocumentError>,
    existing: Option<&str>,
    requested: &str,
) -> Result<EditAction<'a>, DocumentError> {
    checked?;
    if let Some(fingerprint) = existing {
        replay_fingerprint(fingerprint, requested)?;
        return Ok(EditAction::Replay);
    }
    match command {
        Command::Grant(subject, _) => Ok(EditAction::CheckRecipient(subject.as_str())),
        _ => Ok(EditAction::Apply),
    }
}

/// Rule — Require the final guard and select the exact recipient, source or metadata compare-exchange.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures edit_commit_result(command, checked, source, result)))]
pub fn edit_commit(
    command: &Command,
    checked: Result<(), DocumentError>,
    source: bool,
) -> Result<(CommitTarget, Option<&str>), DocumentError> {
    checked?;
    let recipient = match command {
        Command::Grant(subject, _) => Some(subject.as_str()),
        _ => None,
    };
    Ok((commit_target(recipient.is_some(), source), recipient))
}

/// Rule — Use cached credentials only beyond the sixty-second margin. Refresh early only when permitted and no flight already exists.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cache_decision_result(remaining, ahead, flight, ready, result)))]
pub fn cache_decision(
    remaining: Option<u128>,
    ahead: u128,
    flight: bool,
    ready: bool,
) -> Result<(bool, bool), DocumentError> {
    let usable = matches!(remaining, Some(nanos) if nanos > 60_000_000_000);
    let early = matches!(remaining, Some(nanos) if nanos < ahead);
    let start = refresh_action(usable, early, flight, ready)?;
    Ok((usable, start))
}

/// Rule — Require a nonempty token within the response limit and a lifetime from two minutes through one day.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures token_reply_result(token, seconds, result)))]
pub fn token_reply(token: &str, seconds: u64) -> Result<(), DocumentError> {
    let bytes = token.as_bytes();
    if bytes.is_empty() || bytes.len() > 16 * 1024 || !matches!(seconds, 120..=86_400) {
        return Err(DocumentError::Unavailable);
    }
    Ok(())
}

/// Rule — After a lost deletion CAS replay only a retained receipt. Preserve the lookup failure and refuse a missing receipt as a conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lost_delete_result(stored, result)))]
pub fn lost_delete<T>(stored: Result<Option<T>, DocumentError>) -> Result<T, DocumentError> {
    stored?.ok_or(DocumentError::Conflict)
}

/// Rule — An existing authority may be renewed or recreated only for the exact source and its matching charge state.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reservation_choice_result(authority, source, charged, result)))]
pub fn reservation_choice(
    authority: &Authority,
    source: &DocumentSourceReservation,
    charged: bool,
) -> Result<bool, DocumentError> {
    let actual = &authority.source;
    let exact = actual.owner_hash.as_str() == source.owner_hash.as_str()
        && actual.document_id.as_str() == source.document_id.as_str()
        && actual.sha256.as_str() == source.sha256.as_str()
        && actual.bytes == source.bytes;
    reservation_action(authority.state, exact, charged)
}

/// Rule — Require a single object debit before any refund. Debit the exact object and release a document only when no active record or other object remains and the slot permits release.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settlement_debit_result(source, removed, active, other, slot, result)))]
pub fn settlement_debit(
    source: &DocumentSourceReservation,
    removed: u64,
    active: bool,
    other: bool,
    slot: bool,
) -> Result<[i64; 3], DocumentError> {
    owner_fenced(removed)?;
    let release = document_refund(active, other, slot);
    Ok(refund(release, source.bytes))
}

/// Rule — Ordinary writes must fit both receipt and byte limits before aggregate validation. Reserved revocations still require valid aggregates.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures write_priority_result(enabled, revoke, receipts, measured, aggregate, result)))]
pub fn write_priority(
    enabled: bool,
    revoke: bool,
    receipts: usize,
    measured: Result<usize, DocumentError>,
    aggregate: Result<(), DocumentError>,
) -> Result<(), DocumentError> {
    if write_budget(enabled, revoke, receipts)? && !write_fits(enabled, revoke, receipts, measured?)
    {
        return Err(DocumentError::Capacity);
    }
    aggregate
}

mod retention;
pub use retention::{erase_comments, revoke_links};

/// Rule — Match the exact decoded key and generation to the request. Confirm only a successful deletion under fence version two.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures confirmed_delete_result(error, deleted, actual, requested, version, result)))]
pub fn confirmed_delete(
    error: bool,
    deleted: bool,
    actual: (&str, u64),
    requested: (&str, u64),
    version: u64,
) -> Result<(), DocumentError> {
    deletion_receipt(
        error,
        deleted,
        actual.0 == requested.0,
        actual.1 == requested.1,
        version,
    )
}

/// Rule — Bind a new publication to the charged owner, document, live source revision and exact immutable reference. An edit must advance its own expected revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_input_result(view, rows@, source, owner_hash, key, edit, result)))]
pub fn publication_input(
    view: &DocumentView,
    rows: &[StoredRevision],
    source: &DocumentSourceReservation,
    owner_hash: &str,
    key: &str,
    edit: Option<u64>,
) -> Result<(), DocumentError> {
    publication_source(
        source.owner_hash.as_str() == owner_hash,
        source.document_id.as_str() == view.id.as_str()
            && references(rows, view.revision, &source.sha256, source.bytes, key),
        view.revision,
        view.source_revision,
        edit,
    )
}

/// Rule — Require a valid source, exact authority identity and versions, bounded generation and a valid reservation. Only a pending delete carries a lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authority_fields_result(authority, schema, version, key, expected, kind, result)))]
pub fn authority_fields(
    authority: &Authority,
    schema: Option<i64>,
    version: Option<i64>,
    key: &str,
    expected: &str,
    kind: &str,
) -> Result<(), DocumentError> {
    let reservation = authority.reservation.as_str();
    if checked_source(&authority.source).is_err()
        || schema != Some(1)
        || version != Some(1)
        || key != expected
        || kind != "source_commit"
        || !valid_custody(
            authority.state,
            authority.generation,
            authority.delete_generation,
            authority.fence,
            authority.lease.is_some(),
        )
        || !digest_bytes(reservation.as_bytes())
    {
        return Err(DocumentError::Corrupt);
    }
    if let Some(lease) = &authority.lease {
        let holder = lease.holder.as_str();
        if !digest_bytes(holder.as_bytes()) {
            return Err(DocumentError::Corrupt);
        }
    }
    Ok(())
}

/// Rule — A retained deletion forbids charging. An exact object charge only renews authority. A new object reserves the exact plan using the document charge and source bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures charge_selection_result(deleted, object, document, usage, limits, source, enabled, result)))]
pub fn charge_selection(
    deleted: bool,
    object: Option<bool>,
    document: Option<bool>,
    usage: [u64; 3],
    limits: [u64; 3],
    source: &DocumentSourceReservation,
    enabled: bool,
) -> Result<Option<[ChargeEffect; 5]>, DocumentError> {
    permit_charge(deleted)?;
    match object {
        Some(true) => return Ok(None),
        Some(false) => return Err(DocumentError::Corrupt),
        None => {}
    }
    let new_document = match document {
        Some(true) => false,
        Some(false) => return Err(DocumentError::Corrupt),
        None => true,
    };
    Ok(Some(charge_plan(
        usage,
        limits,
        new_document,
        source.bytes,
        enabled,
    )?))
}

/// Rule — Return the exact prefix up to the requested limit. A subsequent page exists only when at least one supplied row was omitted.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures page_window_result(rows@, limit, result)))]
pub fn page_window<T>(rows: Vec<T>, limit: usize) -> (Vec<T>, bool) {
    let more = rows.len() > limit;
    let mut items = rows;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant items@ == rows@.take(items.len() as int),
            items.len() <= rows@.len(),
            more == (rows@.len() > limit),
            items.len() >= limit || items.len() == rows@.len(),
        decreases items.len()
    ))]
    while items.len() > limit {
        items.pop();
    }
    (items, more)
}

/// Rule — Reject a server error before reporting mismatches. Otherwise report every mismatch in wire order and authorize only an exact receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures upload_confirmation_result(error, actual, expected, fenced, version, result)))]
pub fn upload_confirmation(
    error: bool,
    actual: (&str, u64, u64, &str),
    expected: (&str, u64, u64, &str),
    fenced: bool,
    version: u64,
) -> Result<([bool; 5], Result<(), DocumentError>), DocumentError> {
    let flags = upload_receipt(error, actual, expected, fenced, version)?;
    Ok((flags, accept_upload(flags)))
}

/// Rule — Every authority transition must name the same owner, document, digest and retained byte count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures source_identity_result(left, right, result)))]
pub fn source_identity(
    left: &DocumentSourceReservation,
    right: &DocumentSourceReservation,
) -> bool {
    left.owner_hash.as_str() == right.owner_hash.as_str()
        && left.document_id.as_str() == right.document_id.as_str()
        && left.sha256.as_str() == right.sha256.as_str()
        && left.bytes == right.bytes
}

/// Rule — A deletion may write its audit only after an exact owner fence and a live revision CAS. A losing CAS writes no obligation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_fence_result(matched, live, replaced, result)))]
pub fn deletion_fence(matched: u64, live: bool, replaced: u64) -> Result<bool, DocumentError> {
    if matched != 1 {
        return Err(DocumentError::Conflict);
    }
    Ok(live && replaced > 0)
}

/// Rule — An erasing recipient prevents a grant. A free recipient permits only a single matched document to commit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grant_write_result(erasing, matched, result)))]
pub fn grant_write(erasing: bool, matched: u64) -> Result<bool, DocumentError> {
    if erasing {
        return Err(DocumentError::ShareRecipientUnavailable);
    }
    Ok(matched == 1)
}

/// Rule — Never retry an uncertain grant commit. Only a confirmed transient failure permits a fresh attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grant_retry_result(unknown, transient, result)))]
pub fn grant_retry(unknown: bool, transient: bool) -> Result<(), DocumentError> {
    if !unknown && transient {
        Ok(())
    } else {
        Err(DocumentError::Unavailable)
    }
}

/// Rule — Return the original immutable row at the first requested revision, defaulting to the current source version.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures source_entry_result(rows@, requested, latest, result)))]
pub fn source_entry(
    rows: &[StoredRevision],
    requested: Option<u64>,
    latest: u64,
) -> Result<&StoredRevision, DocumentError> {
    let index = select_revision(rows, requested, latest)?;
    Ok(&rows[index])
}

/// Rule — Read a live document only for its owner or an exact grant or link. Commenting also requires owner or comment authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures record_admission_result(view, shares@, links@, caller, digest, comment, result)))]
pub fn record_admission(
    view: &DocumentView,
    shares: &[DocumentShare],
    links: &[StoredLink],
    caller: &str,
    digest: Option<&str>,
    comment: bool,
) -> Result<(), DocumentError> {
    let right = current_access(&view.owner_subject, caller, shares, links, digest);
    authorize_access(right, comment)
}

/// Rule — Hash a presented link only for a non-owner and only when the original token is exactly 64 lowercase hex bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures token_input_result(owner, caller, token, result)))]
pub fn token_input<'a>(owner: &str, caller: &str, token: Option<&'a str>) -> Option<&'a str> {
    if owner == caller {
        return None;
    }
    let value = token?;
    if digest_bytes(value.as_bytes()) {
        Some(value)
    } else {
        None
    }
}

/// Rule — Advance the live revision using the requested command revision and only the revocation reserve available to that command.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures edit_revision_result(command, previous, receipts, reserve, result)))]
pub fn edit_revision(
    command: &Command,
    previous: u64,
    receipts: usize,
    reserve: bool,
) -> Result<u64, DocumentError> {
    let policy = mutation_policy(command);
    next_revision(
        receipts,
        reserve,
        policy.revokes_access,
        previous,
        policy.expected,
    )
}

/// Rule — Reuse a legacy token only beyond the expiry margin and only when the rejected token is different.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_cached_result(remaining, cached, rejected, result)))]
pub fn legacy_cached(remaining: u128, cached: &str, rejected: Option<&str>) -> bool {
    remaining > 60_000_000_000 && !option_text_equal(rejected, Some(cached))
}

/// Rule — A stored cursor belongs to its own scan lane. Absent fields resume at the beginning and only a nonnegative serial is valid.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scan_position_result(lane, key, serial, result)))]
pub fn scan_position(
    lane: ScanLane,
    key: Option<String>,
    serial: Option<i64>,
) -> Result<(Option<String>, u64), DocumentError> {
    if let Some(value) = &key {
        let (_, _, prefix) = lane.fields();
        if !byte_prefix(value.as_str().as_bytes(), prefix.as_bytes()) {
            return Err(DocumentError::Corrupt);
        }
    }
    let serial = match serial {
        Some(number) => counter(Some(number))?,
        None => 0,
    };
    Ok((key, serial))
}

/// The conditional BSON cursor update for one scan lane.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct ScanCursorWrite {
    pub cursor_field: &'static str,
    pub serial_field: &'static str,
    /// Absent denotes the initial state, which admits a missing or zero serial.
    pub expected_serial: Option<i64>,
    pub next_serial: i64,
    pub next: Option<String>,
}

/// Rule — Advance one serial in its BSON signed range. Only zero admits a missing previous serial. Persist the exact cursor selected by the same lane.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scan_write_result(lane, serial, next, result)))]
pub fn scan_write(
    lane: ScanLane,
    serial: u64,
    next: Option<String>,
) -> Result<ScanCursorWrite, DocumentError> {
    if serial >= i64::MAX as u64 {
        return Err(DocumentError::Capacity);
    }
    let (cursor_field, serial_field, _) = lane.fields();
    let serial = serial as i64;
    Ok(ScanCursorWrite {
        cursor_field,
        serial_field,
        expected_serial: if serial == 0 { None } else { Some(serial) },
        next_serial: serial + 1,
        next,
    })
}

/// Rule — Validate every original link identifier and digest. Reject a repeated identifier within the document.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_links_result(links@, result)))]
pub fn stored_links(links: &[StoredLink]) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= links.len(), link_fields(links@, i as int),
            distinct_link_ids(links@, i as int),
        decreases links.len() - i
    ))]
    while i < links.len() {
        let link = &links[i];
        let id = link.metadata.id.as_str();
        let digest = link.token_sha256.as_str();
        if !id_bytes(id.as_bytes(), b"dln_") || !digest_bytes(digest.as_bytes()) {
            return false;
        }
        let mut j = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant j <= i < links.len(), id@ == links@[i as int].metadata.id@,
                link_fields(links@, i as int + 1), distinct_link_ids(links@, i as int),
                no_link_id(links@, id@, j as int),
            decreases i - j
        ))]
        while j < i {
            if links[j].metadata.id.as_str() == id {
                return false;
            }
            j += 1;
        }
        i += 1;
    }
    true
}

/// Rule — Every retained comment must have an original unique identifier, valid author and body, and an existing immutable revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_comments_result(comments@, rows@, result)))]
pub fn stored_comments(comments: &[DocumentComment], rows: &[StoredRevision]) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= comments.len(), comment_fields(comments@, rows@, i as int),
            distinct_comment_ids(comments@, i as int),
        decreases comments.len() - i
    ))]
    while i < comments.len() {
        let comment = &comments[i];
        let id = comment.id.as_str();
        if !id_bytes(id.as_bytes(), b"dcm_")
            || !subject_text(&comment.author_subject)
            || !checked_comment(&comment.body)
            || select_revision(rows, Some(comment.document_revision), 0).is_err()
        {
            return false;
        }
        let mut j = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant j <= i < comments.len(), id@ == comments@[i as int].id@,
                comment_fields(comments@, rows@, i as int + 1),
                distinct_comment_ids(comments@, i as int),
                no_comment_id(comments@, id@, j as int),
            decreases i - j
        ))]
        while j < i {
            if comments[j].id.as_str() == id {
                return false;
            }
            j += 1;
        }
        i += 1;
    }
    true
}

/// Rule — An immutable history must end at the live source and have an exact validated key for each strictly increasing entry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_history_result(view, rows@, keys@, result)))]
pub fn stored_history(view: &DocumentView, rows: &[StoredRevision], keys: &[String]) -> bool {
    if rows.is_empty()
        || rows.len() != keys.len()
        || !latest_source(view, &rows[rows.len() - 1].metadata)
    {
        return false;
    }
    let mut index = 0;
    let mut previous = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(), rows.len() == keys.len(), rows.len() > 0,
            latest_source_result(view, &rows[rows.len() as int-1].metadata, true),
            previous == if index == 0 { 0 } else { rows[index as int - 1].metadata.revision },
            history_prefix(view, rows@, keys@, index as int),
        decreases rows.len() - index
    ))]
    while index < rows.len() {
        if !stored_entry(&rows[index], previous, view.revision, &keys[index]) {
            return false;
        }
        previous = rows[index].metadata.revision;
        index += 1;
    }
    true
}

/// Plans applied by the Mongo document reclamation worker.
pub mod reclamation_checks;

use super::{
    id_bytes, markdown_bytes, owner_write, recipient_text, source_integrity, stored_counts,
    stored_origin, stored_owner_title, subject_text, title_text, DocumentAccess, DocumentError,
    DocumentRevision, DocumentView, StoredRevision,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("document_effects_spec.rs");

/// Invalid spellings are indistinguishable from missing documents on deletion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_id_result(id@, result)))]
pub fn deletion_id(id: &[u8]) -> Result<(), DocumentError> {
    if id_bytes(id, b"doc_") {
        Ok(())
    } else {
        Err(DocumentError::NotFound)
    }
}

/// A missing live owner row warrants one tombstone lookup. Other failures are final.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_owner_read_result(read, result)))]
pub fn deletion_owner_read<T>(read: Result<T, DocumentError>) -> Result<Option<T>, DocumentError> {
    match read {
        Ok(record) => Ok(Some(record)),
        Err(DocumentError::NotFound) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Validate a requested reclamation receipt before reading the tombstone.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quota_receipt_request_result(id, result)))]
pub fn quota_receipt_request(id: Option<&str>) -> Result<Option<&str>, DocumentError> {
    match id {
        Some(id) if !id_bytes(id.as_bytes(), b"doc_") => Err(DocumentError::Invalid),
        _ => Ok(id),
    }
}

/// Only a retained tombstone can back a named reclamation receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quota_receipt_result(read, result)))]
pub fn required_tombstone<T>(read: Option<T>) -> Result<T, DocumentError> {
    match read {
        Some(receipt) => Ok(receipt),
        None => Err(DocumentError::NotFound),
    }
}

/// A configured quota port supplies the snapshot. An absent port leaves quota disabled.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quota_port_result(port, result)))]
pub fn quota_port<T>(
    port: Option<T>,
) -> Result<T, crate::document_artifacts::DocumentQuotaSnapshot> {
    match port {
        Some(port) => Ok(port),
        None => Err(crate::document_artifacts::DocumentQuotaSnapshot::Disabled),
    }
}

/// A directory outage leaves all grants visible with their original subject IDs.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures share_display_result(read, result)))]
pub fn share_display<T, E>(read: Option<Result<T, E>>) -> (Option<T>, bool) {
    match read {
        Some(Ok(names)) => (Some(names), false),
        Some(Err(_)) => (None, true),
        None => (None, false),
    }
}

/// Invalid and self-recipient queries skip an exact lookup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_recipient_query_result(caller, query, result)))]
pub fn exact_recipient_query<'a>(caller: &str, query: &'a str) -> Option<&'a str> {
    if recipient_text(query, caller) {
        Some(query)
    } else {
        None
    }
}

/// A directory exact hit requests fresh standing on the queried subject.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_recipient_standing_result(hit, query, result)))]
pub fn exact_recipient_standing<'a, T>(hit: &Option<T>, query: &'a str) -> Option<(&'a str, bool)> {
    match hit {
        Some(_) => Some((query, true)),
        None => None,
    }
}

/// Fuzzy candidates with valid subject IDs use cached standing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fuzzy_recipient_standing_result(caller, subject, result)))]
pub fn fuzzy_recipient_standing<'a>(caller: &str, subject: &'a str) -> Option<(&'a str, bool)> {
    if recipient_text(subject, caller) {
        Some((subject, false))
    } else {
        None
    }
}

/// Erasure takes precedence over directory configuration and lookup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recipient_lookup_result(erasing, port, result)))]
pub fn recipient_lookup<T>(erasing: bool, port: Option<T>) -> Result<T, DocumentError> {
    if erasing {
        return Err(DocumentError::ShareRecipientUnavailable);
    }
    super::directory_port(port)
}

/// Size takes precedence over invalid title, Markdown or supplied origin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_creation_input_result(title, source@, origin, result)))]
pub fn document_creation_input(
    title: &str,
    source: &[u8],
    origin: Option<&str>,
) -> Result<(), DocumentError> {
    let origin = match origin {
        Some(origin) => id_bytes(origin.as_bytes(), b"agt_"),
        None => true,
    };
    owner_write(
        source.len(),
        title_text(title) && markdown_bytes(source) && origin,
    )
}

/// The same observed bytes must match the stored length and digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_source_digest_result(actual, recorded, computed, expected, result)))]
pub fn document_source_digest(
    actual: usize,
    recorded: u64,
    computed: &str,
    expected: &str,
) -> Result<(), DocumentError> {
    source_integrity(actual, recorded, computed == expected)
}

/// A comment continuation must name an exact comment ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures comment_cursor_result(after, result)))]
pub fn comment_cursor(after: Option<&str>) -> Result<(), DocumentError> {
    if let Some(cursor) = after {
        if !id_bytes(cursor.as_bytes(), b"dcm_") {
            return Err(DocumentError::Invalid);
        }
    }
    Ok(())
}

/// Borrow the applicable retained collections in their domain roles.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StoredDocumentCollections<'a> {
    pub history: &'a [StoredRevision],
    pub grants: &'a [super::DocumentShare],
    pub links: &'a [super::StoredLink],
    pub comments: &'a [super::DocumentComment],
    pub receipts: usize,
}

/// Validate retained scalar metadata before deriving per-revision object keys.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_document_metadata_result(metadata, search, lowercase, runtime, collections, times, result)))]
pub fn stored_document_metadata(
    metadata: &DocumentView,
    search: &str,
    lowercase: &str,
    runtime: Option<&str>,
    collections: StoredDocumentCollections<'_>,
    times: (Option<u64>, Option<u64>),
) -> Result<(), DocumentError> {
    let origin = match &metadata.origin_agent_id {
        Some(id) => Some(id.as_str()),
        None => None,
    };
    if stored_origin(runtime, origin)
        && id_bytes(metadata.id.as_str().as_bytes(), b"doc_")
        && subject_text(&metadata.owner_subject)
        && title_text(&metadata.title)
        && stored_owner_title(metadata, search, lowercase)
        && stored_counts(
            metadata.revision,
            metadata.source_revision,
            collections.history.len(),
            collections.grants.len(),
            collections.links.len(),
            collections.comments.len(),
            collections.receipts,
        )
        && times.0.is_some()
        && times.1.is_some()
    {
        Ok(())
    } else {
        Err(DocumentError::Corrupt)
    }
}

/// The retained history, recipients, links and comments must each satisfy their integrity rules.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_document_collections_result(metadata, history@, keys@, grants@, links@, comments@, result)))]
pub fn stored_document_collections(
    metadata: &DocumentView,
    history: &[StoredRevision],
    keys: &[String],
    grants: &[super::DocumentShare],
    links: &[super::StoredLink],
    comments: &[super::DocumentComment],
) -> Result<(), DocumentError> {
    if super::stored_history(metadata, history, keys)
        && super::grant_set(grants, &metadata.owner_subject)
        && super::stored_links(links)
        && super::stored_comments(comments, history)
    {
        Ok(())
    } else {
        Err(DocumentError::Corrupt)
    }
}

/// The initial durable fields before the store attaches the empty receipt map.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InitialDocument {
    pub metadata: DocumentView,
    pub revisions: Vec<StoredRevision>,
    pub shares: Vec<super::DocumentShare>,
    pub links: Vec<super::StoredLink>,
    pub comments: Vec<super::DocumentComment>,
    pub runtime_author: Option<String>,
}

/// Build the first owner view and matching immutable source revision from the same inputs.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_document_result(id, owner, title, origin, source, at, guarded, result)))]
pub fn initial_document(
    id: String,
    owner: String,
    title: String,
    origin: Option<String>,
    source: (String, u64, String),
    at: String,
    guarded: bool,
) -> InitialDocument {
    let (sha256, size_bytes, object_key) = source;
    let runtime_author = if guarded {
        match &origin {
            Some(agent) => Some(agent.clone()),
            None => None,
        }
    } else {
        None
    };
    let revision = StoredRevision {
        metadata: DocumentRevision {
            revision: 1,
            title: title.clone(),
            sha256: sha256.clone(),
            size_bytes,
            created_at: at.clone(),
            author_subject: owner.clone(),
        },
        object_key,
    };
    let metadata = DocumentView {
        id,
        owner_subject: owner,
        title,
        revision: 1,
        source_revision: 1,
        sha256,
        size_bytes,
        created_at: at.clone(),
        updated_at: at,
        origin_agent_id: origin,
        access: DocumentAccess::Owner,
    };
    InitialDocument {
        metadata,
        revisions: vec![revision],
        shares: Vec::new(),
        links: Vec::new(),
        comments: Vec::new(),
        runtime_author,
    }
}

/// The final retained revision supplies the existing object key for an edit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prior_source_key_result(history@, result)))]
pub fn prior_source_key(history: &[StoredRevision]) -> Result<&str, DocumentError> {
    match history.last() {
        Some(last) => Ok(last.object_key.as_str()),
        None => Err(DocumentError::Corrupt),
    }
}

/// Preserve the live source for metadata-only edits, or install the uploaded source as a unit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures edit_source_result(old(metadata), final(metadata), previous, upload, result)))]
pub fn edit_source(
    metadata: &mut DocumentView,
    previous: String,
    upload: Option<(String, String, u64)>,
) -> String {
    match upload {
        Some((object, digest, bytes)) => {
            metadata.sha256 = digest;
            metadata.size_bytes = bytes;
            object
        }
        None => previous,
    }
}

/// Only successful comments and link creations expose their corresponding receipt payload.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mutation_payload_result(command, document, comments@, links@, result)))]
pub fn mutation_payload(
    command: &super::Command,
    document: DocumentView,
    comments: &[super::DocumentComment],
    links: &[super::StoredLink],
) -> super::DocumentMutation {
    super::DocumentMutation {
        document,
        comment: if matches!(command, super::Command::Comment(_)) {
            match comments.last() {
                Some(last) => Some(super::DocumentComment {
                    id: last.id.clone(),
                    author_subject: last.author_subject.clone(),
                    body: last.body.clone(),
                    document_revision: last.document_revision,
                    created_at: last.created_at.clone(),
                }),
                None => None,
            }
        } else {
            None
        },
        link: if matches!(command, super::Command::Link(_)) {
            match links.last() {
                Some(last) => Some(super::DocumentLink {
                    id: last.metadata.id.clone(),
                    permission: last.metadata.permission,
                    created_at: last.metadata.created_at.clone(),
                }),
                None => None,
            }
        } else {
            None
        },
    }
}

/// Bind runtime publication to the authenticated owner and replace supplied Agent attribution.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures runtime_creation_subject_result(owner, agent, final(origin), result)
))]
pub fn runtime_creation_subject<'a>(
    owner: &'a str,
    agent: &str,
    origin: &mut Option<String>,
) -> &'a str {
    *origin = Some(agent.to_string());
    owner
}

/// Retained requester fields after host authentication.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DocumentRequesterEvidence<'a> {
    pub sandbox: &'a str,
    pub conversation: &'a str,
    pub runtime: (&'a str, &'a str, &'a str, Option<&'a str>, Option<u64>),
    pub creation: Vec<u8>,
}

/// The same owner, Agent, runtime and creation evidence must still hold before publication.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures requester_still_current_result(observed, expected, result)))]
pub fn requester_still_current(
    observed: (&str, &str, DocumentRequesterEvidence<'_>),
    expected: (&str, &str, DocumentRequesterEvidence<'_>),
) -> bool {
    let (owner, agent, observed) = observed;
    let (old_owner, old_agent, expected) = expected;
    let (runtime, version, bound_at, boot, generation) = observed.runtime;
    let (old_runtime, old_version, old_bound_at, old_boot, old_generation) = expected.runtime;
    let generation_matches = match (generation, old_generation) {
        (Some(value), Some(old)) => value == old,
        (None, None) => true,
        _ => false,
    };
    let matches = observed.creation.len() == expected.creation.len()
        && super::byte_prefix(observed.creation.as_slice(), expected.creation.as_slice());
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        if matches {
            assert(observed.creation@ =~= expected.creation@);
        }
    }
    owner == old_owner
        && agent == old_agent
        && observed.sandbox == expected.sandbox
        && observed.conversation == expected.conversation
        && runtime == old_runtime
        && version == old_version
        && bound_at == old_bound_at
        && super::option_text_equal(boot, old_boot)
        && generation_matches
        && matches
}

/// Compare storage and comment keys by their original bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_key_order_result(left@, right@, result)))]
pub fn document_key_order(left: &[u8], right: &[u8]) -> core::cmp::Ordering {
    use core::cmp::Ordering;

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= left.len(), index <= right.len(),
            super::is_prefix_to(left@, right@, index as int),
        decreases left.len() - index
    ))]
    while index < left.len() && index < right.len() {
        if left[index] < right[index] {
            return Ordering::Less;
        }
        if left[index] > right[index] {
            return Ordering::Greater;
        }
        index += 1;
    }
    if left.len() < right.len() {
        Ordering::Less
    } else if left.len() > right.len() {
        Ordering::Greater
    } else {
        Ordering::Equal
    }
}

/// Recheck the same request and the retained document attribution in one decision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_request_authority_result(observed, expected, stored, result)))]
pub fn runtime_request_authority(
    observed: (&str, &str, DocumentRequesterEvidence<'_>),
    expected: (&str, &str, DocumentRequesterEvidence<'_>),
    stored: Option<(&str, Option<&str>)>,
) -> Result<(), DocumentError> {
    let (owner, agent, _) = observed;
    let unchanged = requester_still_current(observed, expected);
    super::runtime_authority(unchanged, owner, agent, stored)
}

verus! {

pub open spec fn deletion_id_result(id: Seq<u8>, result: Result<(), DocumentError>) -> bool {
    result == if super::id_bytes_result(id, b"doc_"@, true) { Ok(()) } else { Err(DocumentError::NotFound) }
}

pub open spec fn deletion_owner_read_result<T>(read: Result<T, DocumentError>, result: Result<Option<T>, DocumentError>) -> bool {
    &&& (result == Ok(None)) <==> (read == Err(DocumentError::NotFound))
    &&& read is Ok ==> result == Ok(Some(read->Ok_0))
    &&& read is Err && read->Err_0 != DocumentError::NotFound ==> result == Err(read->Err_0)
}

pub open spec fn quota_receipt_request_result(id: Option<&str>, result: Result<Option<&str>, DocumentError>) -> bool {
    let valid = id is None || super::id_bytes_result(vstd::utf8::encode_utf8(id->Some_0@), b"doc_"@, true);
    result == if valid { Ok(id) } else { Err(DocumentError::Invalid) }
}

pub open spec fn quota_receipt_result<T>(read: Option<T>, result: Result<T, DocumentError>) -> bool {
    &&& (result is Ok) <==> (read is Some)
    &&& result is Ok ==> result->Ok_0 == read->Some_0
    &&& read is None ==> result == Err(DocumentError::NotFound)
}

pub open spec fn quota_port_result<T>(port: Option<T>, result: Result<T, crate::document_artifacts::DocumentQuotaSnapshot>) -> bool {
    &&& (result is Ok) <==> (port is Some)
    &&& result is Ok ==> result->Ok_0 == port->Some_0
    &&& port is None ==> result == Err(crate::document_artifacts::DocumentQuotaSnapshot::Disabled)
}

pub open spec fn share_display_result<T, E>(read: Option<Result<T, E>>, result: (Option<T>, bool)) -> bool {
    &&& result.1 == (read is Some && read->Some_0 is Err)
    &&& (result.0 is Some) == (read is Some && read->Some_0 is Ok)
    &&& result.0 is Some ==> result.0->Some_0 == read->Some_0->Ok_0
}

pub open spec fn exact_recipient_query_result(caller: &str, query: &str, result: Option<&str>) -> bool {
    &&& (result is Some) <==> super::recipient_text_result(query, caller, true)
    &&& result is Some ==> result->Some_0@ == query@
}

pub open spec fn exact_recipient_standing_result<T>(hit: &Option<T>, query: &str, result: Option<(&str, bool)>) -> bool {
    &&& (result is Some) <==> (hit is Some)
    &&& result is Some ==> result->Some_0.0@ == query@ && result->Some_0.1
}

pub open spec fn fuzzy_recipient_standing_result(caller: &str, subject: &str, result: Option<(&str, bool)>) -> bool {
    &&& (result is Some) <==> super::recipient_text_result(subject, caller, true)
    &&& result is Some ==> result->Some_0.0@ == subject@ && !result->Some_0.1
}

pub open spec fn recipient_lookup_result<T>(erasing: bool, port: Option<T>, result: Result<T, DocumentError>) -> bool {
    match result {
        Ok(value) => !erasing && port == Some(value),
        Err(DocumentError::ShareRecipientUnavailable) => erasing,
        Err(DocumentError::RecipientDirectoryUnavailable) => !erasing && port is None,
        _ => false,
    }
}

pub open spec fn document_creation_input_result(title: &str, source: Seq<u8>, origin: Option<&str>, result: Result<(), DocumentError>) -> bool {
    let valid = super::title_text_result(title, true) && super::markdown_bytes_result(source, true)
        && (origin is None || super::id_bytes_result(vstd::utf8::encode_utf8(origin->Some_0@), b"agt_"@, true));
    result == if source.len() > 1048576 { Err(DocumentError::SourceTooLarge) }
        else if valid { Ok(()) } else { Err(DocumentError::Invalid) }
}

pub open spec fn document_source_digest_result(actual: usize, recorded: u64, computed: &str, expected: &str, result: Result<(), DocumentError>) -> bool {
    result == if actual == recorded && actual <= 1048576 && computed@ == expected@ { Ok(()) }
        else { Err(DocumentError::Corrupt) }
}

pub open spec fn comment_cursor_result(after: Option<&str>, result: Result<(), DocumentError>) -> bool {
    result == if after is None || super::id_bytes_result(vstd::utf8::encode_utf8(after->Some_0@), b"dcm_"@, true) {
        Ok(())
    } else { Err(DocumentError::Invalid) }
}

pub open spec fn stored_document_metadata_result(
    metadata: &DocumentView, search: &str, lowercase: &str, runtime: Option<&str>,
    collections: StoredDocumentCollections<'_>, times: (Option<u64>, Option<u64>), result: Result<(), DocumentError>,
) -> bool {
    let origin_agrees = runtime is None || (metadata.origin_agent_id is Some
        && runtime->Some_0@ == metadata.origin_agent_id->Some_0@
        && super::id_bytes_result(vstd::utf8::encode_utf8(runtime->Some_0@), b"agt_"@, true));
    let valid = origin_agrees
        && super::id_bytes_result(vstd::utf8::encode_utf8(metadata.id@), b"doc_"@, true)
        && super::valid_subject_text(metadata.owner_subject@)
        && vstd::utf8::encode_utf8(metadata.title@).len() <= 240
        && super::has_nonblank(metadata.title@, metadata.title@.len() as int)
        && !super::has_control(metadata.title@, metadata.title@.len() as int)
        && super::stored_owner_title_result(metadata, search, lowercase, true)
        && super::counts_result(metadata.revision, metadata.source_revision, collections.history@.len() as usize, collections.grants@.len() as usize,
            collections.links@.len() as usize, collections.comments@.len() as usize, collections.receipts, true)
        && times.0 is Some && times.1 is Some;
    result == if valid { Ok(()) } else { Err(DocumentError::Corrupt) }
}

pub open spec fn stored_document_collections_result(
    metadata: &DocumentView, history: Seq<StoredRevision>, keys: Seq<String>,
    grants: Seq<super::DocumentShare>, links: Seq<super::StoredLink>, comments: Seq<super::DocumentComment>,
    result: Result<(), DocumentError>,
) -> bool {
    let valid = super::stored_history_result(metadata, history, keys, true)
        && (forall|i: int| 0 <= i < grants.len() ==> {
            let subject = (#[trigger] grants[i]).subject@;
            super::valid_subject_text(subject) && subject != metadata.owner_subject@
                && (forall|j: int| 0 <= j < i ==> #[trigger] grants[j].subject@ != subject)
        })
        && super::stored_links_result(links, true)
        && super::stored_comments_result(comments, history, true);
    result == if valid { Ok(()) } else { Err(DocumentError::Corrupt) }
}

pub open spec fn initial_document_result(
    id: String, owner: String, title: String, origin: Option<String>, source: (String, u64, String),
    at: String, guarded: bool, result: InitialDocument,
) -> bool {
    &&& result.metadata == DocumentView { id, owner_subject: owner, title, revision: 1, source_revision: 1,
        sha256: source.0, size_bytes: source.1, created_at: at, updated_at: at,
        origin_agent_id: origin, access: DocumentAccess::Owner }
    &&& result.revisions@ =~= seq![StoredRevision { object_key: source.2,
        metadata: DocumentRevision { revision: 1, author_subject: owner, title,
            sha256: source.0, size_bytes: source.1, created_at: at } }]
    &&& result.shares@.len() == 0 && result.links@.len() == 0 && result.comments@.len() == 0
    &&& result.runtime_author == if guarded { origin } else { None }
}


pub open spec fn prior_source_key_result(history: Seq<StoredRevision>, result: Result<&str, DocumentError>) -> bool {
    &&& (result == Err(DocumentError::Corrupt)) <==> (history.len() == 0)
    &&& (result is Ok) <==> (history.len() > 0)
    &&& result is Ok ==> result->Ok_0@ == history.last().object_key@
}

pub open spec fn edit_source_result(
    before: &DocumentView, after: &DocumentView, previous: String,
    upload: Option<(String, String, u64)>, result: String,
) -> bool {
    let (key, sha256, size_bytes) = match upload {
        Some(value) => value,
        None => (previous, before.sha256, before.size_bytes),
    };
    &&& result == key
    &&& *after == (DocumentView { sha256, size_bytes, ..*before })
}

pub open spec fn mutation_payload_result(
    command: &super::Command, document: DocumentView, comments: Seq<super::DocumentComment>,
    links: Seq<super::StoredLink>, result: super::DocumentMutation,
) -> bool {
    &&& result.document == document
    &&& result.comment == if command is Comment && comments.len() > 0 { Some(comments.last()) } else { None }
    &&& result.link == if command is Link && links.len() > 0 { Some(links.last().metadata) } else { None }
}

pub open spec fn runtime_creation_subject_result(owner: &str, agent: &str, origin: &Option<String>, result: &str) -> bool {
    &&& result@ == owner@
    &&& origin is Some && origin->Some_0@ == agent@
}


pub open spec fn requester_still_current_result(
    observed: (&str, &str, DocumentRequesterEvidence<'_>),
    expected: (&str, &str, DocumentRequesterEvidence<'_>), result: bool,
) -> bool {
    let left = observed.2;
    let right = expected.2;
    let (runtime, version, bound, boot, generation) = left.runtime;
    let (old_runtime, old_version, old_bound, old_boot, old_generation) = right.runtime;
    result == (observed.0@ == expected.0@ && observed.1@ == expected.1@
        && left.sandbox@ == right.sandbox@ && left.conversation@ == right.conversation@
        && (runtime@, version@, bound@, generation)
            == (old_runtime@, old_version@, old_bound@, old_generation)
        && super::option_text_result(boot, old_boot, true)
        && left.creation@ =~= right.creation@)
}

pub open spec fn document_key_order_result(left: Seq<u8>, right: Seq<u8>, result: core::cmp::Ordering) -> bool {
    match result {
        core::cmp::Ordering::Greater => super::after_cursor_result(left, right, true),
        core::cmp::Ordering::Less => super::after_cursor_result(right, left, true),
        core::cmp::Ordering::Equal => left =~= right,
    }
}

pub open spec fn runtime_request_authority_result(
    observed: (&str, &str, DocumentRequesterEvidence<'_>),
    expected: (&str, &str, DocumentRequesterEvidence<'_>),
    stored: Option<(&str, Option<&str>)>,
    result: Result<(), DocumentError>,
) -> bool {
    let matches_requester = requester_still_current_result(observed, expected, true);
    let matches_document = stored is None || (stored->Some_0.0@ == observed.0@
        && stored->Some_0.1 is Some && stored->Some_0.1->Some_0@ == observed.1@);
    result == if matches_requester && matches_document { Ok(()) } else { Err(DocumentError::NotFound) }
}

}

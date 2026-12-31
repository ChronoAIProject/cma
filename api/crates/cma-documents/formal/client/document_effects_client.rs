use cma_documents::rules::*;
use cma_documents::document_artifacts::DocumentQuotaSnapshot;
use vstd::prelude::*;

verus! {

pub fn deletion_gate(id: &[u8])
    requires id_bytes_result(id@, b"doc_"@, true)
{
    let malformed = deletion_id(b"missing");
    let valid = deletion_id(id);
    assert(valid == Ok(()) && malformed == Err(DocumentError::NotFound)); // checks deletion_id_result with document_effects_client::deletion_gate in document_effects_boundary::deletion_and_quota_dispatch
}

pub fn deletion_reads() {
    let found = deletion_owner_read(Ok(7));
    let missing = deletion_owner_read::<u64>(Err(DocumentError::NotFound));
    let refused = deletion_owner_read::<u64>(Err(DocumentError::Unavailable));
    assert(found == Ok(Some(7)) && missing == Ok(None) && refused == Err(DocumentError::Unavailable)); // checks deletion_owner_read_result with document_effects_client::deletion_reads in document_effects_boundary::deletion_and_quota_dispatch
}

pub fn quota_request(id: &str, wrong: &str)
    requires id_bytes_result(vstd::utf8::encode_utf8(id@), b"doc_"@, true),
        vstd::utf8::encode_utf8(wrong@).len() == 5,
{
    let named = quota_receipt_request(Some(id));
    let absent = quota_receipt_request(None);
    let malformed = quota_receipt_request(Some(wrong));
    assert(absent == Ok(None) && named == Ok(Some(id)) && malformed == Err(DocumentError::Invalid)); // checks quota_receipt_request_result with document_effects_client::quota_request in document_effects_boundary::deletion_and_quota_dispatch
}

pub fn quota_missing() {
    let found = required_tombstone(Some(7));
    let missing = required_tombstone::<u64>(None);
    assert(found == Ok(7) && missing == Err(DocumentError::NotFound)); // checks quota_receipt_result with document_effects_client::quota_missing in document_effects_boundary::deletion_and_quota_dispatch
}

pub fn quota_disabled() {
    let port = quota_port(Some(7));
    let disabled = quota_port::<u64>(None);
    assert(port == Ok(7) && disabled == Err(DocumentQuotaSnapshot::Disabled)); // checks quota_port_result with document_effects_client::quota_disabled in document_effects_boundary::deletion_and_quota_dispatch
}

pub fn share_names() {
    let found = share_display::<u64, u64>(Some(Ok(7)));
    let failed = share_display::<u64, u64>(Some(Err(5)));
    let unconfigured = share_display::<u64, u64>(None);
    assert(found == (Some(7), false) && failed == (None, true) && unconfigured == (None, false)); // checks share_display_result with document_effects_client::share_names in document_effects_boundary::recipient_directory_dispatch
}

pub fn exact_query(other: &str)
    requires recipient_text_result(other, "alice", true)
{
    let own = exact_recipient_query("alice", "alice");
    let selected = exact_recipient_query("alice", other);
    assert(own is None && selected is Some && selected->Some_0@ == other@); // checks exact_recipient_query_result with document_effects_client::exact_query in document_effects_boundary::recipient_directory_dispatch
}

pub fn exact_standing() {
    let found = exact_recipient_standing(&Some(7), "bob");
    let missing = exact_recipient_standing::<u64>(&None, "bob");
    assert(found is Some && found->Some_0.0@ == "bob"@ && found->Some_0.1 && missing is None); // checks exact_recipient_standing_result with document_effects_client::exact_standing in document_effects_boundary::recipient_directory_dispatch
}

pub fn fuzzy_standing(other: &str)
    requires recipient_text_result(other, "alice", true)
{

    let found = fuzzy_recipient_standing("alice", other);
    let own = fuzzy_recipient_standing("alice", "alice");
    assert(found is Some && found->Some_0.0@ == other@ && !found->Some_0.1 && own is None); // checks fuzzy_recipient_standing_result with document_effects_client::fuzzy_standing in document_effects_boundary::recipient_directory_dispatch
}

pub fn recipient_probe() {
    let allowed = recipient_lookup(false, Some(7));
    let erasing = recipient_lookup(true, Some(7));
    let both = recipient_lookup::<u64>(true, None);
    let unavailable = recipient_lookup::<u64>(false, None);
    assert(allowed == Ok(7) && erasing == Err(DocumentError::ShareRecipientUnavailable) && both == Err(DocumentError::ShareRecipientUnavailable) && unavailable == Err(DocumentError::RecipientDirectoryUnavailable)); // checks recipient_lookup_result with document_effects_client::recipient_probe in document_effects_boundary::recipient_directory_dispatch
}

pub fn creation_input(title: &str, source: &[u8], foreign_id: &str)
    requires title_text_result(title, true), markdown_bytes_result(source@, true),
        vstd::utf8::encode_utf8(foreign_id@).len() == 9,
{
    proof { reveal_strlit(" "); }
    let allowed = document_creation_input(title, source, None);
    let empty = document_creation_input(title, b"", None);
    let blank = document_creation_input(" ", source, None);
    let foreign = document_creation_input(title, source, Some(foreign_id));
    assert(allowed == Ok(()) && empty == Err(DocumentError::Invalid) && blank == Err(DocumentError::Invalid) && foreign == Err(DocumentError::Invalid)); // checks document_creation_input_result with document_effects_client::creation_input in document_effects_boundary::document_creation_and_source_fields
}

pub fn source_bytes() {
    let valid = document_source_digest(4, 4, "digest", "digest");
    let different = document_source_digest(4, 4, "other", "digest");
    let length = document_source_digest(3, 4, "digest", "digest");
    assert(valid == Ok(()) && different == Err(DocumentError::Corrupt) && length == Err(DocumentError::Corrupt)); // checks document_source_digest_result with document_effects_client::source_bytes in document_effects_boundary::document_creation_and_source_fields
}

pub fn cursor_shape(valid_id: &str, other_id: &str)
    requires id_bytes_result(vstd::utf8::encode_utf8(valid_id@), b"dcm_"@, true),
        vstd::utf8::encode_utf8(other_id@).len() == 3,
{
    let absent = comment_cursor(None);
    let valid = comment_cursor(Some(valid_id));
    let malformed = comment_cursor(Some(other_id));
    assert(absent == Ok(()) && valid == Ok(()) && malformed == Err(DocumentError::Invalid)); // checks comment_cursor_result with document_effects_client::cursor_shape in document_effects_boundary::document_creation_and_source_fields
}

pub fn starting_fields() {
    let initial = initial_document("doc".to_string(), "owner".to_string(), "title".to_string(), Some("agent".to_string()), ("digest".to_string(), 7, "key".to_string()), "time".to_string(), false);
    let guarded = initial_document("doc".to_string(), "owner".to_string(), "title".to_string(), Some("agent".to_string()), ("digest".to_string(), 7, "key".to_string()), "time".to_string(), true);
    let view = initial.metadata;
    let revision = &initial.revisions[0];
    let author = initial.runtime_author;
    let runtime = guarded.runtime_author;
    assert(initial.shares.len() == 0 && initial.links.len() == 0 && initial.comments.len() == 0 && view.revision == 1 && view.source_revision == 1 && view.owner_subject@ == "owner"@ && view.access == DocumentAccess::Owner && view.created_at@ == "time"@ && view.updated_at@ == "time"@ && revision.object_key@ == "key"@ && revision.metadata.sha256@ == "digest"@ && revision.metadata.size_bytes == 7 && author is None && runtime is Some && runtime->Some_0@ == "agent"@); // checks initial_document_result with document_effects_client::starting_fields in document_effects_boundary::document_creation_and_source_fields
}

fn fixture() -> (result: (DocumentView, StoredRevision))
    ensures result.0.id@ == "doc_00000000000000000000000000000001"@, result.0.owner_subject@ == "alice"@,
        result.0.origin_agent_id is None, result.0.title@ == "Title"@, result.0.access is Owner, result.0.revision == 1, result.0.source_revision == 1,
        result.0.sha256@ == "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"@,
        result.0.size_bytes == 4, result.0.updated_at@ == "time"@,
        result.1.object_key@ == "requested"@, result.1.metadata.author_subject@ == "alice"@,
        result.1.metadata.revision == 1, result.1.metadata.title@ == result.0.title@, result.1.metadata.sha256@ == result.0.sha256@,
        result.1.metadata.size_bytes == result.0.size_bytes, result.1.metadata.created_at@ == "time"@,
{
    proof { reveal_strlit("doc_00000000000000000000000000000001"); reveal_strlit("alice"); reveal_strlit("Title"); reveal_strlit("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"); reveal_strlit("requested"); }
    let mut initial = initial_document(
        "doc_00000000000000000000000000000001".to_string(), "alice".to_string(), "Title".to_string(), None,
        ("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(), 4, "requested".to_string()),
        "time".to_string(), false,
    );
    let revision = initial.revisions.pop().unwrap();
    (initial.metadata, revision)
}

pub fn stored_metadata(view: &DocumentView, history: &[StoredRevision])
    requires id_bytes_result(vstd::utf8::encode_utf8(view.id@), b"doc_"@, true),
        valid_subject_text(view.owner_subject@),
        vstd::utf8::encode_utf8(view.title@).len() <= 240, has_nonblank(view.title@, view.title@.len() as int),
        !has_control(view.title@, view.title@.len() as int),
        view.access is Owner, view.revision == 1, view.source_revision == 1, history.len() == 1,
{
    let good = stored_document_metadata(view, "title", "title", None, StoredDocumentCollections { history, grants: &[], links: &[], comments: &[], receipts: 0 }, (Some(1), Some(2)));
    let missing = stored_document_metadata(view, "title", "title", None, StoredDocumentCollections { history, grants: &[], links: &[], comments: &[], receipts: 0 }, (Some(1), None));
    assert(good == Ok(()) && missing == Err(DocumentError::Corrupt)); // checks stored_document_metadata_result with document_effects_client::stored_metadata in document_effects_boundary::stored_document_aggregate_boundaries
}

pub fn stored_collections(view: &DocumentView, rows: &[StoredRevision], keys: &[String], bad_links: &[StoredLink])
    requires stored_history_result(view, rows@, keys@, true),
        bad_links.len() == 1, vstd::utf8::encode_utf8(bad_links@[0].metadata.id@).len() != 36,
{
    let exact = stored_document_collections(view, rows, keys, &[], &[], &[]);
    let corrupt = stored_document_collections(view, rows, keys, &[], bad_links, &[]);
    proof {
        assert(!cma_documents::rules::link_fields(bad_links@, 1)) by {
            assert(!id_bytes_result(vstd::utf8::encode_utf8(bad_links@[0].metadata.id@), b"dln_"@, true));
        };
    }
    assert(exact == Ok(()) && corrupt == Err(DocumentError::Corrupt)); // checks stored_document_collections_result with document_effects_client::stored_collections in document_effects_boundary::stored_document_aggregate_boundaries
}

pub fn edited_source() {
    let (mut keep, _) = fixture();
    let (mut change, _) = fixture();
    let old = edit_source(&mut keep, "old".to_string(), None);
    let new = edit_source(&mut change, "old".to_string(), Some(("new".to_string(), "new-digest".to_string(), 8)));
    assert(old@ == "old"@ && keep.size_bytes == 4 && new@ == "new"@ && change.sha256@ == "new-digest"@ && change.size_bytes == 8 && change.source_revision == 1); // checks edit_source_result with document_effects_client::edited_source in document_effects_boundary::mutation_and_runtime_fields
}

pub fn mutation_receipt(comment: DocumentComment, older: DocumentLink, link: DocumentLink) {
    let (view, _) = fixture();
    let (other_view, _) = fixture();
    let (link_view, _) = fixture();
    let supplied = Command::Comment(CreateDocumentComment { body: "comment".to_string(), document_revision: Some(1) });
    let publish = Command::Link(CreateDocumentLink {
        expected_revision: 1, permission: DocumentPermission::Read, token: "token".to_string(),
    });
    let banned = Command::Revoke("reader".to_string(), 1);
    let links = [
        StoredLink { metadata: older, token_sha256: "old".to_string() },
        StoredLink { metadata: link, token_sha256: "new".to_string() },
    ];
    let present = mutation_payload(&supplied, view, &[comment], &links);
    let linked = mutation_payload(&publish, link_view, &[], &links);
    let absent = mutation_payload(&banned, other_view, &[], &links);
    assert(present.comment == Some(comment) && present.link is None && linked.link == Some(link) && linked.comment is None && absent.comment is None && absent.link is None); // checks mutation_payload_result with document_effects_client::mutation_receipt in document_effects_boundary::mutation_and_runtime_fields
}

pub fn creation_requester() {
    let mut origin = Some("old".to_string());
    let owner = runtime_creation_subject("alice", "agent", &mut origin);
    assert(owner@ == "alice"@ && origin is Some && origin->Some_0@ == "agent"@); // checks runtime_creation_subject_result with document_effects_client::creation_requester in document_effects_boundary::mutation_and_runtime_fields
}

fn evidence(version: &str) -> (result: DocumentRequesterEvidence<'_>)
    ensures result.sandbox@ == "sandbox"@, result.conversation@ == "conversation"@,
        result.runtime.0@ == "runtime"@, result.runtime.1@ == version@, result.runtime.2@ == "time"@,
        result.runtime.3 is None, result.runtime.4 == Some(9), result.creation@ == seq![7u8],
{
    let mut creation = Vec::new();
    creation.push(7);
    DocumentRequesterEvidence { sandbox: "sandbox", conversation: "conversation",
        runtime: ("runtime", version, "time", None, Some(9)), creation }
}

pub fn retained_requester() {
    let admitted = requester_still_current(("owner", "agent", evidence("v1")), ("owner", "agent", evidence("v1")));
    let version = requester_still_current(("owner", "agent", evidence("v2")), ("owner", "agent", evidence("v1")));
    let subject = requester_still_current(("other", "agent", evidence("v1")), ("owner", "agent", evidence("v1")));
    assert(admitted && !version && !subject); // checks requester_still_current_result with document_effects_client::retained_requester in document_effects_boundary::mutation_and_runtime_fields
}

pub fn key_order() {
    let prefix = document_key_order(&[], &[1]);
    let reverse = document_key_order(&[2], &[1]);
    let same = document_key_order(&[], &[]);
    proof {
        assert(is_prefix_to([2u8]@, [1u8]@, 0));
        assert(after_cursor_result([2u8]@, [1u8]@, true));
        assert(after_cursor_result([1u8]@, Seq::<u8>::empty(), true));
    }
    assert(prefix is Less && reverse is Greater && same is Equal); // checks document_key_order_result with document_effects_client::key_order in document_effects_boundary::document_creation_and_source_fields
}

pub fn history_source_key() {
    let (_, mut first) = fixture();
    let (_, last) = fixture();
    first.object_key = "previous".to_string();
    let history = [first, last];
    let current = prior_source_key(&history);
    let absent = prior_source_key(&[]);
    assert(current is Ok && current->Ok_0@ == "requested"@ && absent == Err(DocumentError::Corrupt)); // checks prior_source_key_result with document_effects_client::history_source_key in document_effects_boundary::mutation_and_runtime_fields
}

pub fn runtime_document_attribution() {
    let exact = runtime_request_authority(("owner", "agent", evidence("v1")), ("owner", "agent", evidence("v1")),
        Some(("owner", Some("agent"))));
    let absent = runtime_request_authority(("owner", "agent", evidence("v1")), ("owner", "agent", evidence("v1")), None);
    let wrong = runtime_request_authority(("owner", "agent", evidence("v1")), ("owner", "agent", evidence("v1")),
        Some(("owner", Some("other"))));
    assert(exact == Ok(()) && absent == Ok(()) && wrong == Err(DocumentError::NotFound)); // checks runtime_request_authority_result with document_effects_client::runtime_document_attribution in document_effects_boundary::mutation_and_runtime_fields
}

}

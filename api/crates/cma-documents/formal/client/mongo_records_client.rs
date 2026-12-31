use cma_documents::rules::mongo_records::*;
use cma_documents::rules::{DocumentError, DocumentShare};
use vstd::prelude::*;

verus! {

pub fn check_bson_revision(revision: u64) {
    let actual = bson_revision(revision);
    let bound = bson_revision(i64::MAX as u64);
    let over = bson_revision(i64::MAX as u64 + 1);
    assert((actual is Ok) == (revision <= i64::MAX as u64) && (actual is Ok ==> actual->Ok_0 as int == revision as int) && bound == Ok(i64::MAX) && over == Err(DocumentError::Corrupt)); // checks bson_revision_result with mongo_records_client::check_bson_revision in mongo_record_and_baseline_boundaries
}

pub fn check_recipient_index(shares: &[DocumentShare]) {
    let index = recipient_index(shares);
    let none = recipient_index(&[]);
    assert(index@.len() == shares@.len() && (forall|i: int| 0 <= i < shares@.len() ==> #[trigger] index@[i]@ == shares@[i].subject@) && none@.len() == 0); // checks recipient_index_result with mongo_records_client::check_recipient_index in mongo_record_and_baseline_boundaries
}

pub fn check_document_envelope_keys() {
    let keys = document_envelope_keys();
    assert(keys@[0]@ == "_id"@ && keys@[1]@ == "document_schema_version"@ && keys@[2]@ == "owner_subject"@ && keys@[3]@ == "revision"@ && keys@[4]@ == "title_search"@ && keys@[5]@ == "recipient_subjects"@ && keys@[6]@ == "record"@); // checks document_envelope_keys_result with mongo_records_client::check_document_envelope_keys in mongo_record_and_baseline_boundaries
}

pub fn check_document_envelope_values() {
    let exact = DocumentEnvelopeScalars {
        id: Some("doc-a"), version: Some(1), owner: Some("owner-a"),
        revision: Some(7), title: Some("title"),
    };
    let equal = document_envelope_values(exact, DocumentEnvelopeScalars {
        id: Some("doc-a"), version: Some(1), owner: Some("owner-a"),
        revision: Some(7), title: Some("title"),
    }, true, true);
    let wrong = document_envelope_values(
        DocumentEnvelopeScalars {
            id: Some("doc-a"), version: Some(1), owner: Some("owner-b"),
            revision: Some(7), title: Some("title"),
        },
        DocumentEnvelopeScalars {
            id: Some("doc-a"), version: Some(1), owner: Some("owner-a"),
            revision: Some(7), title: Some("title"),
        },
        true, true,
    );
    assert(equal == Ok(()) && wrong == Err(DocumentError::Corrupt)); // checks document_envelope_values_result with mongo_records_client::check_document_envelope_values in mongo_store::mongo::tests::metadata_roundtrip_rejects_owner_and_index_corruption
}

pub fn check_document_envelope(matches: [bool; 7]) {
    let result = document_envelope(matches);
    let exact = document_envelope([true, true, true, true, true, true, true]);
    let wrong = document_envelope([true, true, true, true, true, false, true]);
    assert((result is Ok) == (forall|i: int| 0 <= i < 7 ==> #[trigger] matches@[i]) && exact == Ok(()) && wrong == Err(DocumentError::Corrupt)); // checks document_envelope_result with mongo_records_client::check_document_envelope in mongo_record_and_baseline_boundaries
}

pub fn check_baseline_selectors(activation: &str, inventory: &str, total: usize) {
    let plan = baseline_selectors(activation, inventory, total);
    let example = baseline_selectors("a", "b", 12);
    let ghost identity = plan.id@ == "activation"@ && plan.pending_phase@ == "preparing"@ && plan.ready_phase@ == "ready"@
        && plan.activation@ == activation@ && plan.inventory@ == inventory@ && !plan.inventory_exists;
    assert(identity && (total as int + 2 <= u64::MAX as int ==> plan.count_limit as int == total as int + 2) && plan.complete_rows == total as i64 && example.count_limit == 14 && example.complete_rows == 12); // checks baseline_selectors_result with mongo_records_client::check_baseline_selectors in mongo_record_and_baseline_boundaries
}

}

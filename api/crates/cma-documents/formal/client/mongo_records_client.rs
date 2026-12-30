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

pub fn check_document_envelope(matches: [bool; 7]) {
    let result = document_envelope(matches);
    let exact = document_envelope([true, true, true, true, true, true, true]);
    let wrong = document_envelope([true, true, true, true, true, false, true]);
    assert((result is Ok) == (forall|i: int| 0 <= i < 7 ==> #[trigger] matches@[i]) && exact == Ok(()) && wrong == Err(DocumentError::Corrupt)); // checks document_envelope_result with mongo_records_client::check_document_envelope in mongo_record_and_baseline_boundaries
}

pub fn check_document_read(error: DocumentError) {
    let absent = document_read(None);
    let deleted = document_read(Some(Ok(true)));
    let live = document_read(Some(Ok(false)));
    let corrupt = document_read(Some(Err(error)));
    assert(absent == Ok(ReadDocument::Absent) && deleted == Ok(ReadDocument::Absent) && live == Ok(ReadDocument::DecodeLive) && corrupt == Err(error)); // checks document_read_result with mongo_records_client::check_document_read in mongo_record_and_baseline_boundaries
}


pub fn check_document_live_row(row: u64, observed: Result<bool, DocumentError>) {
    let actual = document_live_row(Some((row, observed)));
    let absent = document_live_row::<u64>(None);
    let deleted = document_live_row(Some((5u64, Ok(true))));
    let corrupt = document_live_row(Some((5u64, Err(DocumentError::Corrupt))));
    assert((actual == Ok(Some(row))) == (observed == Ok(false)) && (observed is Err ==> actual == Err(observed->Err_0)) && absent == Ok(None) && deleted == Ok(None) && corrupt == Err(DocumentError::Corrupt)); // checks document_live_row_result with mongo_records_client::check_document_live_row in mongo_record_and_baseline_boundaries
}

}

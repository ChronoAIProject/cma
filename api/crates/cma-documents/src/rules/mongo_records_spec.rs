verus! {

pub open spec fn bson_revision_result(revision: u64, result: Result<i64, DocumentError>) -> bool {
    &&& (result == Err(DocumentError::Corrupt)) == (revision > i64::MAX as u64)
    &&& result is Ok ==> result->Ok_0 as int == revision as int
    &&& (result is Ok) == (revision <= i64::MAX as u64)
}

pub open spec fn recipient_index_result(shares: Seq<DocumentShare>, result: Seq<String>) -> bool {
    &&& result.len() == shares.len()
    &&& forall|i: int| 0 <= i < shares.len() ==> #[trigger] result[i]@ == shares[i].subject@
}

pub open spec fn document_envelope_keys_result(result: [&'static str; 7]) -> bool {
    &&& result@[0]@ == "_id"@
    &&& result@[1]@ == "document_schema_version"@
    &&& result@[2]@ == "owner_subject"@
    &&& result@[3]@ == "revision"@
    &&& result@[4]@ == "title_search"@
    &&& result@[5]@ == "recipient_subjects"@
    &&& result@[6]@ == "record"@
}

pub open spec fn document_envelope_result(matches: [bool; 7], result: Result<(), DocumentError>) -> bool {
    let exact = forall|i: int| 0 <= i < 7 ==> #[trigger] matches@[i];
    result == if exact { Ok(()) } else { Err(DocumentError::Corrupt) }
}

pub open spec fn document_read_result(row: Option<Result<bool, DocumentError>>, result: Result<ReadDocument, DocumentError>) -> bool {
    &&& (result == Ok(ReadDocument::Absent)) == (row == None || row == Some(Ok(true)))
    &&& (result == Ok(ReadDocument::DecodeLive)) == (row == Some(Ok(false)))
    &&& match row {
        Some(Err(error)) => result == Err(error),
        _ => result is Ok,
    }
}

pub open spec fn document_live_row_result<T>(
    observed: Option<(T, Result<bool, DocumentError>)>,
    result: Result<Option<T>, DocumentError>,
) -> bool {
    match observed {
        Some((row, state)) => {
            &&& (result == Ok(Some(row))) == (state == Ok(false))
            &&& (result == Ok(None)) == (state == Ok(true))
            &&& state is Err ==> result == Err(state->Err_0)
        },
        None => result == Ok(None),
    }
}
}

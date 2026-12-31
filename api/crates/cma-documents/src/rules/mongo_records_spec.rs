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

pub open spec fn exact_envelope_text(stored: Option<&str>, expected: Option<&str>) -> bool {
    stored is Some && expected is Some && stored->Some_0@ == expected->Some_0@
}

pub open spec fn document_envelope_values_result(
    stored: DocumentEnvelopeScalars<'_>,
    expected: DocumentEnvelopeScalars<'_>,
    recipients: bool,
    embedded: bool,
    result: Result<(), DocumentError>,
) -> bool {
    let exact = exact_envelope_text(stored.id, expected.id)
        && expected.version is Some && stored.version == expected.version
        && exact_envelope_text(stored.owner, expected.owner)
        && expected.revision is Some && stored.revision == expected.revision
        && exact_envelope_text(stored.title, expected.title)
        && recipients && embedded;
    result == if exact { Ok(()) } else { Err(DocumentError::Corrupt) }
}

pub open spec fn document_envelope_result(matches: [bool; 7], result: Result<(), DocumentError>) -> bool {
    let exact = forall|i: int| 0 <= i < 7 ==> #[trigger] matches@[i];
    result == if exact { Ok(()) } else { Err(DocumentError::Corrupt) }
}

pub open spec fn baseline_selectors_result(
    activation: &str, inventory: &str, total: usize, result: BaselineSelectors,
) -> bool {
    &&& result.id@ == "activation"@
    &&& result.pending_phase@ == "preparing"@
    &&& result.ready_phase@ == "ready"@
    &&& result.activation@ == activation@
    &&& result.inventory@ == inventory@
    &&& !result.inventory_exists
    &&& result.count_limit as int == if total as int + 2 <= u64::MAX as int { total as int + 2 } else { u64::MAX as int }
    &&& result.complete_rows == total as i64
}

}

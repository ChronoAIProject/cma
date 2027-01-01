verus! {

pub open spec fn restart_header_rule(
    stored: Option<StoredKey>, schema: Option<i64>, fingerprint: Option<&[u8]>,
    claim: ReceiptKey, expected_schema: i64, expected_fingerprint: &[u8], result: Header,
) -> bool {
    let scoped = stored matches Some(record) && record.count == 3
        && (record.subject matches Some(subject) && subject@ == claim.subject@)
        && (record.operation matches Some(operation) && operation@ == claim.operation@)
        && (record.key matches Some(key) && key@ == claim.key@);
    let envelope_valid = scoped && schema == Some(expected_schema);
    let same_claim = fingerprint matches Some(bytes) && bytes@ =~= expected_fingerprint@;
    match result {
        Header::ReadOutcome => envelope_valid && same_claim,
        Header::Conflict => envelope_valid && fingerprint.is_some() && !same_claim,
        Header::Corrupt => !(envelope_valid && fingerprint.is_some()),
    }
}

pub open spec fn restart_operation_rule(stored: &str, expected: &str, result: bool) -> bool {
    result == (stored@ == expected@)
}

pub open spec fn restart_historical_source_rule(source: HistoricalSource, result: bool) -> bool {
    let revisions = seq![source.worktree, source.workspace, source.sandbox];
    let known_conversation = source.conversation matches Some(conversation) && conversation@.len() > 0;
    let complete = known_conversation && source.runtime && source.open && source.close;
    let eligible = complete && source.fields == 7
        && (forall |i: int| 0 <= i < revisions.len() ==>
            (#[trigger] revisions[i]).is_some() && revisions[i].unwrap() > 0);
    result == eligible
}

}

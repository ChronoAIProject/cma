verus! {
    pub open spec fn restart_header_rule(
        key: bool, schema: Option<i64>, expected: i64, fingerprint: Option<bool>, result: Header,
    ) -> bool {
        let valid = key && schema == Some(expected);
        match result {
            Header::ReadOutcome => valid && fingerprint == Some(true),
            Header::Conflict => valid && fingerprint == Some(false),
            Header::Corrupt => !valid || fingerprint.is_none(),
        }
    }

    pub open spec fn restart_operation_rule(stored: &str, expected: &str, result: bool) -> bool {
        result <==> stored@ == expected@
    }

    pub open spec fn restart_historical_source_rule(source: HistoricalSource, result: bool) -> bool {
        let revisions = seq![source.worktree, source.workspace, source.sandbox];
        let complete = source.conversation && source.runtime && source.open && source.close;
        let eligible = complete && source.fields == 7
            && (forall |i: int| 0 <= i < revisions.len() ==>
                (#[trigger] revisions[i]).is_some() && revisions[i].unwrap() > 0);
        if result { eligible } else { !eligible }
    }
}

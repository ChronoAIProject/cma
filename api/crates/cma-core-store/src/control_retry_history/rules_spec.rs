verus! {
    pub open spec fn retry_append_rule(duplicate: bool, last: u64, result: Append) -> bool {
        match result {
            Append::AlreadyRecorded => duplicate,
            Append::Exhausted => !duplicate && last == u64::MAX,
            Append::At(next) => !duplicate && next as int == last as int + 1,
        }
    }

    pub open spec fn retry_marker_rule(expected: ExpectedMarker, stored: StoredMarker, result: bool) -> bool {
        result == (stored.operation.is_some() && stored.operation.unwrap()@ == expected.operation@
            && (stored.fence, stored.sequence) == (expected.fence, Some(expected.sequence)))
    }

    pub open spec fn retry_witness_rule(normalized: bool, raw: bool, expected: u64, certified: u64, result: bool) -> bool {
        !result <==> (!normalized || !raw || expected != certified)
    }

    pub open spec fn retry_history_rule<T>(read: Option<(bool, T)>, result: Trusted<T>) -> bool {
        match result {
            Trusted::Scan => read.is_none(),
            Trusted::Conflict => read.is_some() && !read.unwrap().0,
            Trusted::Reuse(summary) => read == Some((true, summary)),
        }
    }
}

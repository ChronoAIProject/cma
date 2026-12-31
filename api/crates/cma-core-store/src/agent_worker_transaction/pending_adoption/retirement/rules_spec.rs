verus! {

pub open spec fn adoption_expiry_rule(state: State, expired: bool, live: bool, result: bool) -> bool {
    result <==> {
        &&& state is Admitted
        &&& expired
        &&& !live
    }
}

pub open spec fn adoption_retained_rule(
    same_witness: bool, segmented: Option<bool>, unchanged: Option<bool>, result: RetainedSource,
) -> bool {
    &&& result is Unchanged <==> same_witness && segmented == Some(false) && unchanged == Some(true)
    &&& result is FormatUnreadable <==> same_witness && segmented is None
    &&& result is SourceUnreadable <==> same_witness && segmented == Some(false) && unchanged is None
}

pub open spec fn adoption_receipt_rule<R>(receipt: Option<R>, result: bool) -> bool {
    result <==> receipt is None
}

pub open spec fn adoption_position_rule(
    revision: u64, last_seq: u64, fence: Option<u64>, result: Option<(i64, i64, i64)>,
) -> bool {
    match result {
        Some(stored) => {
            &&& stored.0 as int == revision as int
            &&& stored.1 as int == last_seq as int
            &&& fence matches Some(held) && stored.2 as int == held as int
        },
        None => revision > i64::MAX || last_seq > i64::MAX || (fence matches Some(held) ==> held > i64::MAX),
    }
}

pub open spec fn adoption_settlement_rule(retired: Option<bool>, result: bool) -> bool {
    result <==> retired == Some(true)
}

pub open spec fn adoption_commit_rule<E>(resolution: CommitResolution<E>, result: Option<bool>) -> bool {
    match resolution {
        CommitResolution::Committed => result == Some(true),
        CommitResolution::Retry(_) => result == Some(false),
        CommitResolution::Unknown(_) => result is None,
        CommitResolution::Failed(_) => result is None,
    }
}

}

verus! {

pub open spec fn revive_forward_replay_matches_rule(
    stored: (Option<&str>, Option<&str>),
    expected: (&str, &str),
    confirmed: bool,
) -> bool {
    let dispatch = stored.0 matches Some(digest) && digest@ == expected.0@;
    let receipt = stored.1 matches Some(digest) && digest@ == expected.1@;
    confirmed <==> (dispatch && receipt)
}

pub open spec fn revive_forward_readback_result<DispatchError, ReceiptError>(
    stored: (Result<&str, DispatchError>, Result<&str, ReceiptError>),
    expected: (&str, &str),
    confirmed: bool,
) -> bool {
    let dispatch = stored.0 matches Ok(value) && value@ == expected.0@;
    let receipt = stored.1 matches Ok(value) && value@ == expected.1@;
    confirmed <==> (dispatch && receipt)
}

}

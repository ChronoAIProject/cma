verus! {
pub open spec fn credential_replay_result(state: CredentialReplay, status: u16, result: Option<CredentialReplay>) -> bool {
    let once = state is Available && status == 401;
    &&& (result == Some(CredentialReplay::Used)) == once
    &&& (result is None) == !once
}

pub open spec fn native_list_action_result(status: u16, result: NativeListAction) -> bool {
    &&& (result is Decode) == (200 <= status < 300)
    &&& (result is BucketFallback) == (status == 400)
    &&& (result is Refuse) == (status < 200 || (status >= 300 && status != 400))
}

pub open spec fn transport_retry_available_result(
    enabled: bool,
    retryable: bool,
    attempt: usize,
    limit: usize,
    result: bool,
) -> bool {
    result == (enabled && retryable && attempt as int + 1 < limit as int)
}

pub open spec fn transport_retry_budget_result(remaining_nanos: u128, result: bool) -> bool {
    result == (remaining_nanos >= 3_000_000_000)
}

pub open spec fn storage_write_access_result(read_only: bool, result: Result<(), DocumentError>) -> bool {
    result == if read_only { Err(DocumentError::Invalid) } else { Ok(()) }
}
}

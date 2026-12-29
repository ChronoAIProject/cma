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
}

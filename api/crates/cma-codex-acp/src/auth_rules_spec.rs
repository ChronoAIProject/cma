verus! {

pub open spec fn credential_mode_rule(
    mode: Option<&str>, force_refresh: bool, previous: Option<&str>,
    token: Option<&str>, account: Option<&str>, result: CredentialMode,
) -> bool {
    let has_token = token matches Some(value) && value@.len() > 0;
    let account_identity = account matches Some(id) && id@.len() > 0
        && (previous matches Some(requested) ==> requested@ == id@);
    &&& result is Warm <==> (
        (mode matches Some(name) && name@ == "warm"@) && !force_refresh && previous is None
    )
    &&& result is Subscription <==> (
        (mode matches Some(name) && name@ == "subscription"@) && has_token && account_identity
    )
}

pub open spec fn login_outcome_rule(success: Option<bool>, message: Option<&str>, result: Result<(), &str>) -> bool {
    &&& result is Ok <==> success == Some(true)
    &&& result matches Err(error) ==> (
        (message matches Some(details) ==> error@ == details@)
        && (message is None ==> error@ == "Authentication failed"@)
    )
}

pub open spec fn login_declined_rule(action: Option<&str>, result: bool) -> bool {
    result <==> (action matches Some(name) && name@ == "decline"@)
}

pub open spec fn account_status_rule(kind: Option<&str>, result: AccountStatus) -> bool {
    &&& result is ChatGpt <==> (kind matches Some(name) && name@ == "chatgpt"@)
    &&& result is ApiKey <==> (kind matches Some(name) && name@ == "apiKey"@)
}

pub open spec fn fetch_account_rule(fetched: bool, result: bool) -> bool { result != fetched }

pub open spec fn select_login_field_rule<T>(first: Option<T>, second: Option<T>, third: Option<T>, result: Option<T>) -> bool {
    &&& first is Some ==> result == first
    &&& first is None && second is Some ==> result == second
    &&& first is None && second is None ==> result == third
}

pub open spec fn segment_at(text: Seq<u8>, segment: Seq<u8>, start: int) -> bool {
    text.subrange(start, start + segment.len()) =~= segment
}

pub open spec fn contains_segment(text: Seq<u8>, segment: Seq<u8>) -> bool {
    exists |start: int| 0 <= start && start + segment.len() <= text.len()
        && #[trigger] segment_at(text, segment, start)
}

pub open spec fn login_segment_search_rule(text: Seq<u8>, segment: Seq<u8>, result: bool) -> bool {
    result <==> contains_segment(text, segment)
}

pub open spec fn login_segment_start_rule(text: Seq<u8>, segment: Seq<u8>, start: int, result: bool) -> bool {
    result <==> 0 <= start && start + segment.len() <= text.len() && segment_at(text, segment, start)
}

pub open spec fn login_method_rule(method: Option<&[u8]>, result: LoginMethod) -> bool {
    let device = method matches Some(method) && contains_segment(method@, seq![b'd', b'e', b'v', b'i', b'c', b'e']);
    let chatgpt = method matches Some(method) && contains_segment(method@, seq![b'c', b'h', b'a', b't', b'g', b'p', b't']);
    &&& result is Missing <==> method is None
    &&& result is DeviceCode <==> device
    &&& result is ChatGpt <==> chatgpt && !device
}

}

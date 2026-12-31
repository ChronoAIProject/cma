verus! {

pub open spec fn login_destination_rule(observed: Option<&str>, result: LoginDestination<'_>) -> bool {
    match observed {
        Some(id) => result == LoginDestination::Keyed(id),
        None => result is Fallback,
    }
}

pub open spec fn login_delivery_rule<T>(recipient: &Option<T>, result: &LoginDelivery<T>) -> bool {
    match recipient {
        Some(recipient) => result == &LoginDelivery::Send(*recipient),
        None => result is ReadFallback,
    }
}


pub open spec fn retained_account_rule<T>(value: &AuthValue<T>, result: &Option<T>) -> bool {
    match value {
        AuthValue::Present(original) => result == &Some(*original),
        _ => result is None,
    }
}

pub open spec fn login_provider_call_rule<T>(
    mode: super::auth_rules::CredentialMode, tokens: &Option<T>, result: &LoginProviderCall<T>,
) -> bool {
    &&& result is RememberWarm <==> mode is Warm
    &&& result is AuthRequired <==> !(mode is Warm) && tokens is None
    &&& result matches LoginProviderCall::StartWithTokens(original) ==> tokens == &Some(*original)
}

pub open spec fn refresh_provider_tokens_rule<T>(tokens: &Option<T>, result: &ProviderTokens<T>) -> bool {
    match tokens {
        Some(tokens) => result == &ProviderTokens::Use(*tokens),
        None => result is Refuse,
    }
}

pub open spec fn login_elicitation_rule(url: Option<&str>, code: Option<&str>, result: LoginElicitation<'_>) -> bool {
    &&& result is NoUrl <==> url is None
    &&& result is Url <==> url is Some && code is None
    &&& result matches LoginElicitation::Url { url: value } ==> url == Some(value)
    &&& result matches LoginElicitation::UrlAndCode { url: location, code: value } ==> url == Some(location) && code == Some(value)
}

pub open spec fn login_readback_rule<E>(notice: &Option<Result<(), E>>, result: &LoginReadback<E>) -> bool {
    match notice {
        Some(Ok(())) => result == &LoginReadback::RefreshAccount { warm: false },
        Some(Err(error)) => result == &LoginReadback::Refused(*error),
        None => result is Interrupted,
    }
}

pub open spec fn login_kind_rule(method: super::auth_rules::LoginMethod, result: LoginKind<'_>) -> bool {
    &&& result is MissingMethod <==> method is Missing
    &&& result is UnsupportedMethod <==> method is Unsupported
    &&& method is DeviceCode ==> result == LoginKind::Request("chatgptDeviceCode")
    &&& method is ChatGpt ==> result == LoginKind::Request("chatgpt")
}

pub open spec fn credential_request_rule(force_refresh: bool, previous: Option<&str>, result: &CredentialRequest<'_>) -> bool {
    result.force_refresh == force_refresh && result.previous_account == previous
}

pub open spec fn account_publication_rule<T>(
    observed: Option<&str>, email: Option<&T>, plan: Option<&T>, result: AccountPublication<'_, T>,
) -> bool {
    &&& super::auth_rules::account_status_rule(observed, super::auth_rules::AccountStatus::ChatGpt) <==> result is ChatGpt
    &&& super::auth_rules::account_status_rule(observed, super::auth_rules::AccountStatus::ApiKey) <==> result is ApiKey
    &&& result matches AccountPublication::ChatGpt { email: observed_email, plan: observed_plan } ==>
        email == observed_email && plan == observed_plan
}

pub open spec fn cached_account_rule<T>(read: &Option<AuthValue<T>>, result: &CachedAccount<T>) -> bool {
    &&& result is Keep <==> read is None
    &&& result matches CachedAccount::Replace(value) ==>
        (read matches Some(account) && retained_account_rule(account, value))
}

pub open spec fn credential_reply_rule<T>(mode: super::auth_rules::CredentialMode, reply: &T, result: &CredentialReply<T>) -> bool {
    &&& result is Refused <==> mode is Refuse
    &&& result matches CredentialReply::Accepted { mode: retained, reply: payload } ==> *retained == mode && payload == reply
}

pub open spec fn account_read_plan_rule(mode: AccountReadMode, result: &AccountReadPlan) -> bool {
    &&& !result.refresh_token
    &&& result.forward_error <==> mode is Status
}

pub open spec fn login_token_type_rule<T>(provided: &Option<T>, result: &LoginTokenType<T>) -> bool {
    match provided {
        Some(value) => result == &LoginTokenType::Forward(*value),
        None => result matches LoginTokenType::Default(name) && (*name)@ == "chatgptAuthTokens"@,
    }
}

pub open spec fn keep_passed_token_field_rule(key: &str, result: bool) -> bool {
    !result <==> key@ == "type"@
}

}

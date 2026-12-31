//! Select the existing authentication destination and provider reply.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("auth_delivery_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LoginDestination<'a> {
    Keyed(&'a str),
    Fallback,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures login_destination_rule(observed, result)))]
pub fn login_destination(observed: Option<&str>) -> LoginDestination<'_> {
    match observed {
        Some(id) => LoginDestination::Keyed(id),
        None => LoginDestination::Fallback,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LoginDelivery<T> {
    Send(T),
    ReadFallback,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures login_delivery_rule(&recipient, &result)))]
pub fn login_delivery<T>(recipient: Option<T>) -> LoginDelivery<T> {
    match recipient {
        Some(recipient) => LoginDelivery::Send(recipient),
        None => LoginDelivery::ReadFallback,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AuthValue<T> {
    Missing,
    Null,
    Present(T),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_account_rule(&value, &result)))]
pub fn retained_account<T>(value: AuthValue<T>) -> Option<T> {
    match value {
        AuthValue::Present(value) => Some(value),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LoginProviderCall<T> {
    RememberWarm,
    StartWithTokens(T),
    AuthRequired,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures login_provider_call_rule(mode, &tokens, &result)))]
pub fn login_provider_call<T>(
    mode: super::auth_rules::CredentialMode, tokens: Option<T>,
) -> LoginProviderCall<T> {
    if matches!(mode, super::auth_rules::CredentialMode::Warm) {
        LoginProviderCall::RememberWarm
    } else {
        match tokens {
            Some(tokens) => LoginProviderCall::StartWithTokens(tokens),
            None => LoginProviderCall::AuthRequired,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProviderTokens<T> {
    Use(T),
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_provider_tokens_rule(&tokens, &result)))]
pub fn refresh_provider_tokens<T>(tokens: Option<T>) -> ProviderTokens<T> {
    match tokens {
        Some(tokens) => ProviderTokens::Use(tokens),
        None => ProviderTokens::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LoginElicitation<'a> {
    NoUrl,
    Url { url: &'a str },
    UrlAndCode { url: &'a str, code: &'a str },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures login_elicitation_rule(url, code, result)))]
pub fn login_elicitation<'a>(url: Option<&'a str>, code: Option<&'a str>) -> LoginElicitation<'a> {
    match (url, code) {
        (Some(url), Some(code)) => LoginElicitation::UrlAndCode { url, code },
        (Some(url), None) => LoginElicitation::Url { url },
        (None, _) => LoginElicitation::NoUrl,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LoginReadback<E> {
    Interrupted,
    RefreshAccount { warm: bool },
    Refused(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures login_readback_rule(&notice, &result)))]
pub fn login_readback<E>(notice: Option<Result<(), E>>) -> LoginReadback<E> {
    match notice {
        Some(Ok(())) => LoginReadback::RefreshAccount { warm: false },
        Some(Err(error)) => LoginReadback::Refused(error),
        None => LoginReadback::Interrupted,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LoginKind<'a> {
    Request(&'a str),
    MissingMethod,
    UnsupportedMethod,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures login_kind_rule(method, result)))]
pub fn login_kind(method: super::auth_rules::LoginMethod) -> LoginKind<'static> {
    use super::auth_rules::LoginMethod;
    match method {
        LoginMethod::DeviceCode => LoginKind::Request("chatgptDeviceCode"),
        LoginMethod::ChatGpt => LoginKind::Request("chatgpt"),
        LoginMethod::Missing => LoginKind::MissingMethod,
        LoginMethod::Unsupported => LoginKind::UnsupportedMethod,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CredentialRequest<'a> {
    pub force_refresh: bool,
    pub previous_account: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_request_rule(force_refresh, previous_account, &result)))]
pub fn credential_request(force_refresh: bool, previous_account: Option<&str>) -> CredentialRequest<'_> {
    CredentialRequest { force_refresh, previous_account }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AccountPublication<'a, T> {
    ChatGpt { email: Option<&'a T>, plan: Option<&'a T> },
    ApiKey,
    Unauthenticated,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures account_publication_rule(observed, email, plan, result)))]
pub fn account_publication<'a, T>(
    observed: Option<&str>,
    email: Option<&'a T>,
    plan: Option<&'a T>,
) -> AccountPublication<'a, T> {
    use super::auth_rules::{account_status, AccountStatus};
    match account_status(observed) {
        AccountStatus::ChatGpt => AccountPublication::ChatGpt { email, plan },
        AccountStatus::ApiKey => AccountPublication::ApiKey,
        AccountStatus::Unauthenticated => AccountPublication::Unauthenticated,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CachedAccount<T> {
    Keep,
    Replace(Option<T>),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cached_account_rule(&read, &result)))]
pub fn cached_account_update<T>(read: Option<AuthValue<T>>) -> CachedAccount<T> {
    match read {
        Some(value) => CachedAccount::Replace(retained_account(value)),
        None => CachedAccount::Keep,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CredentialReply<T> {
    Accepted { mode: super::auth_rules::CredentialMode, reply: T },
    Refused,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_reply_rule(mode, &reply, &result)))]
pub fn credential_reply<T>(
    mode: super::auth_rules::CredentialMode, reply: T,
) -> CredentialReply<T> {
    if matches!(mode, super::auth_rules::CredentialMode::Refuse) {
        CredentialReply::Refused
    } else {
        CredentialReply::Accepted { mode, reply }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AccountReadMode {
    Status,
    Refresh,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AccountReadPlan {
    pub refresh_token: bool,
    pub forward_error: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures account_read_plan_rule(mode, &result)))]
pub fn account_read_plan(mode: AccountReadMode) -> AccountReadPlan {
    AccountReadPlan {
        refresh_token: false,
        forward_error: matches!(mode, AccountReadMode::Status),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LoginTokenType<T> {
    Default(&'static str),
    Forward(T),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures login_token_type_rule(&provided, &result)))]
pub fn login_token_type<T>(provided: Option<T>) -> LoginTokenType<T> {
    match provided {
        Some(value) => LoginTokenType::Forward(value),
        None => LoginTokenType::Default("chatgptAuthTokens"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures keep_passed_token_field_rule(key, result)))]
pub fn keep_passed_token_field(key: &str) -> bool {
    key != "type"
}

#[cfg(test)]
#[path = "auth_delivery_tests.rs"]
mod tests;

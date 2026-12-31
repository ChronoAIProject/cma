use cma_codex_acp::{
    account_publication, account_read_plan, cached_account_update, credential_reply,
    credential_request, keep_passed_token_field, login_delivery, login_destination, login_elicitation,
    login_kind, login_provider_call, login_readback, login_token_type, refresh_provider_tokens,
    retained_account, AccountPublication, AccountReadMode, AuthValue, CachedAccount,
    CredentialMode, CredentialReply, LoginDelivery, LoginDestination, LoginElicitation, LoginKind,
    LoginMethod, LoginProviderCall, LoginReadback, LoginTokenType, ProviderTokens,
};
use vstd::prelude::*;

verus! {

pub fn login_uses_the_exact_keyed_recipient_before_fallback() {
    let keyed = login_destination(Some("attempt-3"));
    let unkeyed = login_destination(None);
    assert(keyed == LoginDestination::Keyed("attempt-3") && unkeyed is Fallback); // checks login_destination_rule as auth-login-destination with delivery::login_uses_the_exact_keyed_recipient_before_fallback in auth_delivery::tests::login_admission
    let selected = login_delivery(Some(18u8));
    let fallback = login_delivery::<u8>(None);
    assert(selected == LoginDelivery::Send(18u8) && fallback is ReadFallback); // checks login_delivery_rule as auth-keyed-delivery with delivery::login_uses_the_exact_keyed_recipient_before_fallback in auth_delivery::tests::login_admission
    let confirmed = login_readback::<u8>(Some(Ok(())));
    let failed = login_readback(Some(Err(17u8)));
    let disconnected = login_readback::<u8>(None);
    assert(confirmed == LoginReadback::RefreshAccount { warm: false } && failed == LoginReadback::Refused(17u8) && disconnected is Interrupted); // checks login_readback_rule as auth-login-readback with delivery::login_uses_the_exact_keyed_recipient_before_fallback in auth_delivery::tests::login_admission
}

pub fn provider_calls_preserve_the_native_method_and_reply() {
    let device = login_kind(LoginMethod::DeviceCode);
    let browser = login_kind(LoginMethod::ChatGpt);
    let missing = login_kind(LoginMethod::Missing);
    let unsupported = login_kind(LoginMethod::Unsupported);
    assert(device == LoginKind::Request("chatgptDeviceCode") && browser == LoginKind::Request("chatgpt") && missing is MissingMethod && unsupported is UnsupportedMethod); // checks login_kind_rule as auth-login-kind with delivery::provider_calls_preserve_the_native_method_and_reply in auth_delivery::tests::provider_admission
    let warm = login_provider_call(CredentialMode::Warm, Some(99u8));
    let supplied = login_provider_call(CredentialMode::Subscription, Some(42u8));
    let missing = login_provider_call::<u8>(CredentialMode::Subscription, None);
    assert(warm is RememberWarm && supplied == LoginProviderCall::StartWithTokens(42u8) && missing is AuthRequired); // checks login_provider_call_rule as auth-provider-call with delivery::provider_calls_preserve_the_native_method_and_reply in auth_delivery::tests::provider_admission
    let present = refresh_provider_tokens(Some(42u8));
    let missing = refresh_provider_tokens::<u8>(None);
    assert(present == ProviderTokens::Use(42u8) && missing is Refuse); // checks refresh_provider_tokens_rule as auth-refresh-tokens with delivery::provider_calls_preserve_the_native_method_and_reply in auth_delivery::tests::provider_admission
    let accepted = credential_reply(CredentialMode::Subscription, 42u8);
    let denied = credential_reply(CredentialMode::Refuse, 42u8);
    assert(accepted == CredentialReply::Accepted { mode: CredentialMode::Subscription, reply: 42u8 } && denied is Refused); // checks credential_reply_rule as auth-credential-reply with delivery::provider_calls_preserve_the_native_method_and_reply in auth_delivery::tests::provider_admission
    let default = login_token_type::<u8>(None);
    let supplied = login_token_type(Some(42u8));
    assert((default matches LoginTokenType::Default(name) && name@ == "chatgptAuthTokens"@) && supplied == LoginTokenType::Forward(42u8)); // checks login_token_type_rule as auth-login-token-type with delivery::provider_calls_preserve_the_native_method_and_reply in auth_delivery::tests::provider_admission
    let other = keep_passed_token_field("accessToken");
    let kind = keep_passed_token_field("type");
    assert(other && !kind); // checks keep_passed_token_field_rule as auth-token-field with delivery::provider_calls_preserve_the_native_method_and_reply in auth_delivery::tests::provider_admission
}

pub fn login_prompt_requires_the_present_url_and_keeps_its_code() {
    let prompt = login_elicitation(Some("https://example.test"), Some("named-code"));
    let url_only = login_elicitation(Some("https://example.test"), None);
    let absent = login_elicitation(None, Some("named-code"));
    assert(prompt == LoginElicitation::UrlAndCode { url: "https://example.test", code: "named-code" } && url_only == LoginElicitation::Url { url: "https://example.test" } && absent is NoUrl); // checks login_elicitation_rule as auth-login-elicitation with delivery::login_prompt_requires_the_present_url_and_keeps_its_code in auth_delivery::tests::login_admission
    let observed = credential_request(true, Some("account-a"));
    let first = credential_request(false, None);
    assert(observed.force_refresh && observed.previous_account == Some("account-a") && !first.force_refresh && first.previous_account.is_none()); // checks credential_request_rule as auth-credential-request with delivery::login_prompt_requires_the_present_url_and_keeps_its_code in auth_delivery::tests::login_admission
}

pub fn account_read_updates_only_from_an_observed_reply() {
    let found = retained_account(AuthValue::Present(42u8));
    let absent = retained_account::<u8>(AuthValue::Missing);
    let null = retained_account::<u8>(AuthValue::Null);
    assert(found == Some(42u8) && absent.is_none() && null.is_none()); // checks retained_account_rule as auth-retained-account with delivery::account_read_updates_only_from_an_observed_reply in auth_delivery::tests::account_admission
    let missing = cached_account_update::<u8>(None);
    let clear = cached_account_update::<u8>(Some(AuthValue::Null));
    let replace = cached_account_update(Some(AuthValue::Present(42u8)));
    assert(missing is Keep && clear == CachedAccount::Replace(None) && replace == CachedAccount::Replace(Some(42u8))); // checks cached_account_rule as auth-cached-account with delivery::account_read_updates_only_from_an_observed_reply in auth_delivery::tests::account_admission
    let email = 42u8;
    let plan = 9u8;
    let publication = account_publication(Some("chatgpt"), Some(&email), Some(&plan));
    let unknown = account_publication::<u8>(None, None, None);
    assert(publication == AccountPublication::ChatGpt { email: Some(&email), plan: Some(&plan) } && unknown is Unauthenticated); // checks account_publication_rule as auth-account-publication with delivery::account_read_updates_only_from_an_observed_reply in auth_delivery::tests::account_admission
    let status = account_read_plan(AccountReadMode::Status);
    let refresh = account_read_plan(AccountReadMode::Refresh);
    assert(!status.refresh_token && status.forward_error && !refresh.refresh_token && !refresh.forward_error); // checks account_read_plan_rule as auth-account-read-plan with delivery::account_read_updates_only_from_an_observed_reply in auth_delivery::tests::account_admission
}

}

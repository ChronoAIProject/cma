use super::*;
use crate::auth_rules::{CredentialMode, LoginMethod};

#[test]
fn login_admission() {
    assert!(matches!(
        login_destination(Some("id")),
        LoginDestination::Keyed("id")
    ));
    assert!(matches!(
        login_destination(None),
        LoginDestination::Fallback
    ));
    assert!(matches!(login_delivery(Some(9)), LoginDelivery::Send(9)));
    assert!(matches!(
        login_delivery::<u8>(None),
        LoginDelivery::ReadFallback
    ));
    assert!(matches!(
        login_readback::<u8>(Some(Ok(()))),
        LoginReadback::RefreshAccount { warm: false }
    ));
    assert!(matches!(
        login_readback(Some(Err(11))),
        LoginReadback::Refused(11)
    ));
    assert!(matches!(
        login_readback::<u8>(None),
        LoginReadback::Interrupted
    ));
    assert!(matches!(
        login_elicitation(Some("https://example.test"), Some("code")),
        LoginElicitation::UrlAndCode {
            url: "https://example.test",
            code: "code"
        }
    ));
    assert!(matches!(
        login_elicitation(None, Some("code")),
        LoginElicitation::NoUrl
    ));
    let request = credential_request(true, Some("previous"));
    assert_eq!(
        (request.force_refresh, request.previous_account),
        (true, Some("previous"))
    );
}

#[test]
fn provider_admission() {
    assert!(matches!(
        login_kind(LoginMethod::DeviceCode),
        LoginKind::Request("chatgptDeviceCode")
    ));
    assert!(matches!(
        login_kind(LoginMethod::Unsupported),
        LoginKind::UnsupportedMethod
    ));
    assert!(matches!(
        login_provider_call(CredentialMode::Warm, Some(9)),
        LoginProviderCall::RememberWarm
    ));
    assert!(matches!(
        login_provider_call(CredentialMode::Subscription, Some(9)),
        LoginProviderCall::StartWithTokens(9)
    ));
    assert!(matches!(
        login_provider_call::<u8>(CredentialMode::Subscription, None),
        LoginProviderCall::AuthRequired
    ));
    assert!(matches!(
        refresh_provider_tokens(Some(3)),
        ProviderTokens::Use(3)
    ));
    assert!(matches!(
        refresh_provider_tokens::<u8>(None),
        ProviderTokens::Refuse
    ));
    assert!(matches!(
        credential_reply(CredentialMode::Subscription, 3),
        CredentialReply::Accepted {
            mode: CredentialMode::Subscription,
            reply: 3
        }
    ));
    assert!(matches!(
        credential_reply(CredentialMode::Refuse, 3),
        CredentialReply::Refused
    ));
    assert!(matches!(
        login_token_type::<u8>(None),
        LoginTokenType::Default("chatgptAuthTokens")
    ));
    assert!(matches!(
        login_token_type(Some(14)),
        LoginTokenType::Forward(14)
    ));
    assert!(!keep_passed_token_field("type"));
    assert!(keep_passed_token_field("accessToken"));
}

#[test]
fn account_admission() {
    assert_eq!(retained_account(AuthValue::Present(7)), Some(7));
    assert_eq!(retained_account::<u8>(AuthValue::Null), None);
    assert!(matches!(
        cached_account_update::<u8>(None),
        CachedAccount::Keep
    ));
    assert!(matches!(
        cached_account_update::<u8>(Some(AuthValue::Null)),
        CachedAccount::Replace(None)
    ));
    let email = 14u8;
    let plan = 17u8;
    assert!(matches!(
        account_publication(Some("chatgpt"), Some(&email), Some(&plan)),
        AccountPublication::ChatGpt {
            email: Some(&14),
            plan: Some(&17)
        }
    ));
    assert!(matches!(
        account_publication::<u8>(Some("unknown"), None, None),
        AccountPublication::Unauthenticated
    ));
    let status = account_read_plan(AccountReadMode::Status);
    let refresh = account_read_plan(AccountReadMode::Refresh);
    assert_eq!((status.refresh_token, status.forward_error), (false, true));
    assert_eq!(
        (refresh.refresh_token, refresh.forward_error),
        (false, false)
    );
}

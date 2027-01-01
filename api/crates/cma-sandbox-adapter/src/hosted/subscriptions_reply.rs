use super::{subscriptions::HostedSubscriptionCredential, subscription_policy::subscription_warm_allowed};
use serde::Serialize;
use serde_json::Value;

#[derive(Serialize)]
pub struct Reply<'a> {
    jsonrpc: &'static str,
    id: &'a Value,
    result: Credential<'a>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Credential<'a> {
    Warm {
        mode: &'static str,
    },
    Connected {
        mode: &'static str,
        tokens: Tokens<'a>,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Tokens<'a> {
    access_token: &'a str,
    chatgpt_account_id: &'a str,
    chatgpt_plan_type: Option<&'a str>,
}

/// Borrow the exact native credential until the original serialization completes.
// formal: blocked — Select the original Warm or token reply without copying credential fields. | Serde and Wire credential | Apply the checked Warm mode, return None on refusal and retain the original borrowed fields. | hosted::subscriptions::reply::tests::credential_reply_preserves_warm_rules_and_rejects_bad_identity_before_source
pub fn borrowed_reply<'a>(
    id: &'a Value,
    credential: &'a HostedSubscriptionCredential,
    refresh: bool,
    previous: bool,
) -> Option<Reply<'a>> {
    let result = match credential {
        HostedSubscriptionCredential::Warm if subscription_warm_allowed(refresh, previous) =>
            Credential::Warm { mode: "warm" },
        HostedSubscriptionCredential::Warm => return None,
        HostedSubscriptionCredential::Connected { access_token, account_id, plan_type } =>
            Credential::Connected {
                mode: "subscription",
                tokens: Tokens {
                    access_token: access_token.expose(),
                    chatgpt_account_id: account_id,
                    chatgpt_plan_type: plan_type.as_deref(),
                },
            },
    };
    Some(Reply { jsonrpc: "2.0", id, result })
}

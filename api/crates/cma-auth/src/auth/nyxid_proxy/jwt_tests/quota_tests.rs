//! Who may read account limits through the identity provider.
use super::*;
use layer1_public::rest::account_quota::{
    AccountQuota, AccountQuotaReader, DailyModelBudget, RequestRates, SandboxQuota,
};

const QUOTA: &str = "/api/v1/account/quota";

/// Each account has its own count, so an answer shows whose limits were read.
pub(super) struct AccountLimits;

#[async_trait::async_trait]
impl AccountQuotaReader for AccountLimits {
    async fn read(&self, caller: &Caller) -> AccountQuota {
        let used = match caller.subject.as_str() {
            OWNER => 2,
            "second-person" => 4,
            other => panic!("the limits of {other} were read"),
        };
        AccountQuota {
            sandbox_creation_services: vec!["service-a".into(), "service-b".into()],
            sandboxes: Some(SandboxQuota {
                limit: 5,
                used,
                available: 5 - used,
                observed_at: "2026-12-30T00:00:00Z".into(),
            }),
            daily_model_budget: DailyModelBudget::Inactive,
            request_rates: RequestRates {
                default_per_minute: 60,
                create_per_minute: 6,
                input_per_minute: 30,
                response_input_tier: false,
            },
        }
    }
}

async fn used(assertion: &Value, path: &str) -> Value {
    let (status, body) = send(&app(false), "GET", path, Some(assertion)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let quota = serde_json::from_str::<Value>(&body).unwrap();
    assert_eq!(
        quota["sandbox_creation_services"],
        json!(["service-a", "service-b"])
    );
    quota["sandboxes"]["used"].clone()
}

async fn refused(assertion: &Value) {
    let (status, body) = send(&app(false), "GET", QUOTA, Some(assertion)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(code(&body), "account_quota_requires_owner_session");
}

#[tokio::test]
async fn each_person_reads_the_limits_of_their_own_account() {
    let at = now();
    let second = with(
        at,
        json!({"sub": "second-person", "jti": "assertion-2", "principal_kind": "person"}),
    );
    assert_eq!(used(&person(at), QUOTA).await, 2);
    assert_eq!(used(&second, QUOTA).await, 4);
    // No parameter can name another account.
    for query in ["subject", "owner", "user_id", "account"] {
        let path = format!("{QUOTA}?{query}={OWNER}");
        assert_eq!(used(&second, &path).await, 4, "{query}");
    }
}

#[tokio::test]
async fn an_agent_key_reads_no_limits_through_the_proxy() {
    let fields = json!({"principal_kind": "agent", "api_key_id": "key-1", "owner_sub": OWNER,
        "agent_id": "agent-1"});
    refused(&with(now(), fields)).await;
}

#[tokio::test]
async fn a_service_account_reads_no_limits_through_the_proxy() {
    refused(&with(now(), json!({"principal_kind": "service_account"}))).await;
}

#[tokio::test]
async fn an_organization_agent_reads_no_limits_through_the_proxy() {
    let fields = json!({"principal_kind": "agent", "org_id": "org-1", "agent_id": "agent-1"});
    refused(&with(now(), fields)).await;
}

#[tokio::test]
async fn no_other_assertion_reads_limits() {
    for (case, assertion) in not_a_person(now()) {
        let (status, body) = send(&app(false), "GET", QUOTA, Some(&assertion)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{case}: {body}");
        assert_eq!(
            code(&body),
            "account_quota_requires_owner_session",
            "{case}"
        );
    }
}

#[tokio::test]
async fn a_person_only_reads_the_limits() {
    let app = app(false);
    let person = person(now());
    for method in ["POST", "PUT", "PATCH", "DELETE"] {
        let (status, body) = send(&app, method, QUOTA, Some(&person)).await;
        assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED, "{method}: {body}");
    }
}

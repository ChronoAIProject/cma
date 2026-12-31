use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use cma_connections::{
    subscription_store::{SubscriptionRecord, SubscriptionStore},
    CodexSubscriptions, RuntimeSubscriptionAgent, RuntimeSubscriptionLookup,
    RuntimeSubscriptionLookupError, RuntimeSubscriptionSandbox, RuntimeSubscriptions,
    SubscriptionError,
};
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};
use cma_types::{AgentId, SandboxId, SubjectId};
use layer3_adapter::{
    hosted::{HostedSubscriptionCredential, HostedSubscriptionSource},
    AdapterError, AgentSlot, RuntimeHandle,
};

type Read<T> = Result<T, RuntimeSubscriptionLookupError>;

enum ReadStep {
    Sandbox(Read<Option<RuntimeSubscriptionSandbox>>),
    Standing(Read<bool>),
    Agent(Read<Option<RuntimeSubscriptionAgent>>),
    Tokens(Option<SubscriptionRecord>),
}

struct Script(Mutex<VecDeque<ReadStep>>);

impl Script {
    fn read(&self) -> ReadStep {
        self.0.lock().unwrap().pop_front().expect("unexpected read")
    }
}

#[async_trait::async_trait]
impl RuntimeSubscriptionLookup for Script {
    async fn sandbox(&self, id: &SandboxId) -> Read<Option<RuntimeSubscriptionSandbox>> {
        assert_eq!(id.as_str(), "sandbox");
        match self.read() {
            ReadStep::Sandbox(result) => result,
            _ => panic!("sandbox read out of order"),
        }
    }

    async fn owner_is_erasing(&self, owner: &SubjectId) -> Read<bool> {
        assert_eq!(owner.as_str(), "owner");
        match self.read() {
            ReadStep::Standing(result) => result,
            _ => panic!("standing read out of order"),
        }
    }

    async fn agent(&self, id: &AgentId) -> Read<Option<RuntimeSubscriptionAgent>> {
        assert_eq!(id.as_str(), "agent");
        match self.read() {
            ReadStep::Agent(result) => result,
            _ => panic!("agent read out of order"),
        }
    }
}

#[async_trait::async_trait]
impl SubscriptionStore for Script {
    async fn get(
        &self,
        owner: &SubjectId,
    ) -> Result<Option<SubscriptionRecord>, SubscriptionError> {
        assert_eq!(owner.as_str(), "owner");
        match self.read() {
            ReadStep::Tokens(record) => Ok(record),
            _ => panic!("token read out of order"),
        }
    }

    async fn insert(&self, _: SubscriptionRecord) -> Result<bool, SubscriptionError> {
        panic!("credential lookup cannot enroll a subscription")
    }

    async fn replace(
        &self,
        _: &SubscriptionRecord,
        _: SubscriptionRecord,
    ) -> Result<bool, SubscriptionError> {
        panic!("credential lookup cannot update a missing subscription")
    }
}

async fn lookup(
    steps: impl IntoIterator<Item = ReadStep>,
) -> layer3_adapter::Result<HostedSubscriptionCredential> {
    let script = Arc::new(Script(Mutex::new(steps.into_iter().collect())));
    let subscriptions = CodexSubscriptions::new(script.clone());
    let runtime = RuntimeSubscriptions::new(script.clone(), subscriptions);
    let result = runtime
        .credential(
            "sandbox",
            &RuntimeHandle("runtime".into()),
            &AgentSlot("agent".into()),
            false,
            None,
        )
        .await;
    assert!(script.0.lock().unwrap().is_empty(), "required read omitted");
    result
}

async fn credential(steps: impl IntoIterator<Item = ReadStep>) -> AdapterError {
    lookup(steps)
        .await
        .expect_err("credential unexpectedly returned")
}

fn sandbox() -> RuntimeSubscriptionSandbox {
    RuntimeSubscriptionSandbox {
        owner: SubjectId::new("owner"),
        owns_credentials: true,
        status: SandboxStatus::Active,
        bound_runtime: Some("runtime".into()),
    }
}

fn agent(owner: &str, sandbox: &str, status: AgentStatus) -> RuntimeSubscriptionAgent {
    RuntimeSubscriptionAgent {
        owner: SubjectId::new(owner),
        sandbox: SandboxId(sandbox.into()),
        status,
    }
}

fn rejected(error: AdapterError) {
    assert!(matches!(
        error,
        AdapterError::Rejected(message) if message == "Re-login with Codex subscription to continue"
    ));
}

fn unavailable(error: AdapterError) {
    assert!(matches!(
        error,
        AdapterError::Unavailable(message) if message == "subscription ownership could not be verified"
    ));
}

#[tokio::test]
async fn runtime_subscription_checks_account_before_runtime_and_tokens() {
    let mut invalid = sandbox();
    invalid.bound_runtime = Some("earlier-runtime".into());
    invalid.owns_credentials = false;
    assert!(matches!(
        credential([
            ReadStep::Sandbox(Ok(Some(invalid))),
            ReadStep::Standing(Ok(true))
        ])
        .await,
        AdapterError::AccessRevoked
    ));

    unavailable(
        credential([
            ReadStep::Sandbox(Ok(Some(sandbox()))),
            ReadStep::Standing(Err(RuntimeSubscriptionLookupError)),
        ])
        .await,
    );
}

#[tokio::test]
async fn runtime_subscription_refuses_missing_or_unusable_sandboxes_before_agent_reads() {
    rejected(credential([ReadStep::Sandbox(Ok(None))]).await);
    unavailable(credential([ReadStep::Sandbox(Err(RuntimeSubscriptionLookupError))]).await);

    for invalid in [
        RuntimeSubscriptionSandbox {
            status: SandboxStatus::Paused,
            ..sandbox()
        },
        RuntimeSubscriptionSandbox {
            bound_runtime: None,
            ..sandbox()
        },
        RuntimeSubscriptionSandbox {
            bound_runtime: Some("earlier-runtime".into()),
            ..sandbox()
        },
        RuntimeSubscriptionSandbox {
            owns_credentials: false,
            ..sandbox()
        },
    ] {
        rejected(
            credential([
                ReadStep::Sandbox(Ok(Some(invalid))),
                ReadStep::Standing(Ok(false)),
            ])
            .await,
        );
    }
}

#[tokio::test]
async fn runtime_subscription_reads_tokens_only_for_the_live_bound_owner() {
    for observation in [
        None,
        Some(agent("other-owner", "sandbox", AgentStatus::Ready)),
        Some(agent("owner", "other-sandbox", AgentStatus::Ready)),
        Some(agent("owner", "sandbox", AgentStatus::Stopping)),
    ] {
        rejected(
            credential([
                ReadStep::Sandbox(Ok(Some(sandbox()))),
                ReadStep::Standing(Ok(false)),
                ReadStep::Agent(Ok(observation)),
            ])
            .await,
        );
    }

    unavailable(
        credential([
            ReadStep::Sandbox(Ok(Some(sandbox()))),
            ReadStep::Standing(Ok(false)),
            ReadStep::Agent(Err(RuntimeSubscriptionLookupError)),
        ])
        .await,
    );
    rejected(
        credential([
            ReadStep::Sandbox(Ok(Some(sandbox()))),
            ReadStep::Standing(Ok(false)),
            ReadStep::Agent(Ok(Some(agent("owner", "sandbox", AgentStatus::Ready)))),
            ReadStep::Tokens(None),
        ])
        .await,
    );
}

#[tokio::test]
async fn runtime_subscription_keeps_the_bound_owners_exact_cached_credential() {
    let claims = serde_json::json!({
        "exp": 4_102_444_800u64,
        "https://api.openai.com/auth": {
            "chatgpt_account_id": "fixture-account",
            "chatgpt_plan_type": "fixture-plan"
        }
    });
    let access = format!(
        "fixture.{}.fixture",
        URL_SAFE_NO_PAD.encode(claims.to_string())
    );
    let mut record = SubscriptionRecord::empty(SubjectId::new("owner"));
    record.cache = Some(cma_auth::SecretValue::new(
        serde_json::json!({
            "tokens": {
                "access_token": access,
                "refresh_token": "fixture-refresh",
                "id_token": "fixture-id",
                "account_id": "fixture-account"
            }
        })
        .to_string(),
    ));

    let actual = lookup([
        ReadStep::Sandbox(Ok(Some(sandbox()))),
        ReadStep::Standing(Ok(false)),
        ReadStep::Agent(Ok(Some(agent("owner", "sandbox", AgentStatus::Ready)))),
        ReadStep::Tokens(Some(record)),
    ])
    .await
    .unwrap();
    let HostedSubscriptionCredential::Connected {
        access_token,
        account_id,
        plan_type,
    } = actual
    else {
        panic!("expected the bound owner’s subscription credential");
    };
    assert_eq!(access_token.expose(), access);
    assert_eq!(account_id, "fixture-account");
    assert_eq!(plan_type.as_deref(), Some("fixture-plan"));
}

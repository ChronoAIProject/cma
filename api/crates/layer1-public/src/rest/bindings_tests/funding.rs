use super::*;
use layer2_core::sandbox::financial_admission::{
    FinancialAdmission, FinancialAdmissionError, FinancialPayer, RestrictionReason, SpendingAction,
};

pub(super) fn app_config(
    endpoint: Option<&str>,
    alias: Option<&str>,
    preparation_enabled: bool,
) -> Result<(Router, Arc<InMemorySandboxStore>), String> {
    let fixture = fixture();
    Ok((
        route_service(fixture.service, endpoint, alias, preparation_enabled)?,
        fixture.store,
    ))
}

struct Fixture {
    service: Arc<BindingService>,
    store: Arc<InMemorySandboxStore>,
    sandboxes: Arc<SandboxService>,
}

fn fixture() -> Fixture {
    let store = Arc::new(InMemorySandboxStore::default());
    let profiles = Arc::new(InMemoryProfileStore::default());
    let sandboxes = SandboxService::new(
        store.clone(),
        profiles.clone(),
        SandboxPolicy::default(),
        Arc::new(FixedSandboxCredentialPrerequisite::SetupRequired),
    );
    let resources = BindingResources {
        sandboxes: sandboxes.clone(),
        workspaces: WorkspaceService::new(store.clone(), profiles.clone()),
        agents: AgentService::new(
            store.clone(),
            profiles.clone(),
            Arc::new(Registry),
            layer2_core::RuntimeCapabilities::new([layer2_core::RuntimeCapability::Conversation]),
        ),
    };
    let service = BindingService::new(
        store.clone(),
        resources,
        Arc::new(Custody {
            store: store.clone(),
            keys: Default::default(),
        }),
        BindingPolicy {
            provider: AgentProvider::default(),
            supported_model_api: "responses".into(),
            bounds: ProfileCapacityBounds {
                min_cpu_millis: 250,
                max_cpu_millis: 8000,
                min_memory_mib: 512,
                max_memory_mib: 16384,
            },
            sandbox: Arc::new(SandboxPolicy::default()),
        },
    );
    Fixture {
        service,
        store,
        sandboxes,
    }
}

struct RefusedStanding {
    sandbox: SandboxId,
    failure: FinancialAdmissionError,
}

#[async_trait::async_trait]
impl FinancialAdmission for RefusedStanding {
    async fn require_current(
        &self,
        payer: FinancialPayer<'_>,
        action: SpendingAction,
    ) -> Result<(), FinancialAdmissionError> {
        let FinancialPayer::Sandbox { id, owner } = payer else {
            panic!("binding admission must supply the retained Sandbox");
        };
        assert_eq!(id, &self.sandbox);
        assert_eq!(owner.as_str(), "owner");
        assert_eq!(action, SpendingAction::NewConversation);
        Err(self.failure.clone())
    }
}

#[tokio::test]
async fn c5_mounted_binding_refuses_before_reserving_a_conversation() {
    let restricted = FinancialAdmissionError::Restricted {
        reason: RestrictionReason::BufferExceeded,
        account_ref: "synthetic-account".into(),
        standing_revision: 42,
        top_up_url: "https://identity.example/billing/top-up"
            .parse()
            .map(Box::new)
            .unwrap(),
    };
    for (failure, status, retry) in [
        (restricted, StatusCode::PAYMENT_REQUIRED, None),
        (
            FinancialAdmissionError::Unavailable,
            StatusCode::SERVICE_UNAVAILABLE,
            Some("5"),
        ),
    ] {
        let Fixture {
            service,
            store,
            sandboxes,
        } = fixture();
        let app = route_service(service, None, None, false).unwrap();
        let path = "/api/v1/cmaeg/bindings/binding-funding";
        let created = app
            .clone()
            .oneshot(request("PUT", path, Some(body()), Some(authority())))
            .await
            .unwrap();
        assert_eq!(created.status(), StatusCode::OK);
        let mut binding = store.binding("binding-funding").await.unwrap().unwrap();
        let revision = binding.revision;
        binding.state = BindingState::Ready;
        binding.work = BindingWork::Idle;
        binding
            .advance_revision(layer2_core::now_rfc3339())
            .unwrap();
        readiness::create_backing_resources(&store, &binding).await;
        store
            .save_binding(Some(revision), binding.clone())
            .await
            .unwrap();
        sandboxes
            .attach_financial_admission(Arc::new(RefusedStanding {
                sandbox: binding.sandbox_id.clone(),
                failure: failure.clone(),
            }))
            .unwrap();

        let conversation = format!("{path}/conversations/conversation_funding");
        let response = app
            .oneshot(request("PUT", &conversation, None, Some(authority())))
            .await
            .unwrap();
        assert_eq!(response.status(), status);
        let headers = response.headers();
        assert_eq!(headers[header::CACHE_CONTROL], "private, no-store");
        assert_eq!(
            headers
                .get(header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok()),
            retry
        );
        assert!(!headers.contains_key(header::ETAG));
        assert!(!headers.contains_key("x-cma-response-id"));
        assert_eq!(json_body(response).await["error"]["code"], failure.code());
        assert!(store
            .binding_conversations("binding-funding", binding.generation, None, 100)
            .await
            .unwrap()
            .is_empty());
    }
}

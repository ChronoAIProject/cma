use std::sync::Mutex;

use async_trait::async_trait;
use cma_trigger::connection_routing::{HostedSubscriptionConnection, RoutedServiceConnections};
use cma_types::{ServiceId, SubjectId};
use layer2_core::trigger_domain::{
    BrokerHandoff, BrokerHandoffState, ServiceConnectionBroker, ServiceConnectionError,
    ServiceConnectionMetadata, ServiceConnectionMode, ServiceRequirement, ServiceRequirementState,
};

const SUBSCRIPTION: &str = "cma:codex-subscription";

#[derive(Debug, PartialEq, Eq)]
enum Call {
    ProviderDescription(String, Vec<ServiceId>),
    ProviderRequirements(String, Vec<ServiceId>),
    SubscriptionRequirement(String),
    ProviderStart(String, String, String),
    SubscriptionStart(String, String),
    ProviderState(String, String, String),
    SubscriptionState(String, String),
}

#[derive(Default)]
struct Ports {
    calls: Mutex<Vec<Call>>,
    refuse_provider: bool,
    refuse_subscription: bool,
}

impl Ports {
    fn routed(&self, provider: bool) -> RoutedServiceConnections<'_> {
        RoutedServiceConnections {
            provider: provider.then_some(self as &dyn ServiceConnectionBroker),
            subscription: self,
            subscription_id: SUBSCRIPTION,
        }
    }

    fn record(&self, call: Call) {
        self.calls.lock().unwrap().push(call);
    }

    fn take_calls(&self) -> Vec<Call> {
        std::mem::take(&mut *self.calls.lock().unwrap())
    }
}

#[async_trait]
impl ServiceConnectionBroker for Ports {
    async fn describe_services(
        &self,
        owner: &SubjectId,
        services: &[ServiceId],
    ) -> Result<Vec<ServiceConnectionMetadata>, ServiceConnectionError> {
        self.record(Call::ProviderDescription(
            owner.as_str().into(),
            services.to_vec(),
        ));
        Ok(vec![ServiceConnectionMetadata {
            service: ServiceId::new("github"),
            display_name: Some("GitHub".into()),
            connection_mode: ServiceConnectionMode::Manual,
            setup_url: Some("https://provider.example/connect".into()),
        }])
    }

    async fn requirements(
        &self,
        owner: &SubjectId,
        services: &[ServiceId],
    ) -> Result<Vec<ServiceRequirement>, ServiceConnectionError> {
        self.record(Call::ProviderRequirements(
            owner.as_str().into(),
            services.to_vec(),
        ));
        if self.refuse_provider {
            return Err(ServiceConnectionError::Malformed(
                "provider evidence".into(),
            ));
        }
        Ok(vec![
            requirement("docs", ServiceRequirementState::Inactive),
            requirement("github", ServiceRequirementState::Satisfied),
        ])
    }

    async fn create_handoff(
        &self,
        owner: &SubjectId,
        service: &ServiceId,
        intent_id: &str,
    ) -> Result<BrokerHandoff, ServiceConnectionError> {
        self.record(Call::ProviderStart(
            owner.as_str().into(),
            service.as_str().into(),
            intent_id.into(),
        ));
        Ok(handoff("provider-link"))
    }

    async fn handoff_state(
        &self,
        owner: &SubjectId,
        external_id: &str,
        service: &ServiceId,
    ) -> Result<BrokerHandoffState, ServiceConnectionError> {
        self.record(Call::ProviderState(
            owner.as_str().into(),
            external_id.into(),
            service.as_str().into(),
        ));
        Ok(BrokerHandoffState::Pending)
    }
}

#[async_trait]
impl HostedSubscriptionConnection for Ports {
    async fn subscription_requirement(
        &self,
        owner: &SubjectId,
    ) -> Result<ServiceRequirementState, ServiceConnectionError> {
        self.record(Call::SubscriptionRequirement(owner.as_str().into()));
        if self.refuse_subscription {
            return Err(ServiceConnectionError::Refused);
        }
        Ok(ServiceRequirementState::Missing)
    }

    async fn create_subscription_handoff(
        &self,
        owner: &SubjectId,
        intent_id: &str,
    ) -> Result<BrokerHandoff, ServiceConnectionError> {
        self.record(Call::SubscriptionStart(
            owner.as_str().into(),
            intent_id.into(),
        ));
        Ok(handoff("hosted-link"))
    }

    async fn subscription_handoff_state(
        &self,
        owner: &SubjectId,
        external_id: &str,
    ) -> Result<BrokerHandoffState, ServiceConnectionError> {
        self.record(Call::SubscriptionState(
            owner.as_str().into(),
            external_id.into(),
        ));
        Ok(BrokerHandoffState::Satisfied)
    }
}

fn requirement(service: &str, state: ServiceRequirementState) -> ServiceRequirement {
    ServiceRequirement {
        service: ServiceId::new(service),
        state,
    }
}

fn handoff(external_id: &str) -> BrokerHandoff {
    BrokerHandoff {
        external_id: external_id.into(),
        hosted_url: "https://provider.example/connect".into(),
        expires_at: "2026-12-30T14:00:00Z".into(),
    }
}

#[tokio::test]
async fn routed_requirements_stop_on_provider_refusal_and_restore_request_order() {
    let owner = SubjectId::new("request-owner");
    let services = ["github", SUBSCRIPTION, "github", "docs", SUBSCRIPTION].map(ServiceId::new);
    let provider_call = || {
        Call::ProviderRequirements(
            "request-owner".into(),
            ["github", "github", "docs"].map(ServiceId::new).to_vec(),
        )
    };
    let ports = Ports::default();

    assert_eq!(
        ports.routed(true).requirements(&owner, &services).await,
        Ok(vec![
            requirement("github", ServiceRequirementState::Satisfied),
            requirement(SUBSCRIPTION, ServiceRequirementState::Missing),
            requirement("docs", ServiceRequirementState::Inactive),
        ])
    );
    assert_eq!(
        ports.take_calls(),
        [
            provider_call(),
            Call::SubscriptionRequirement("request-owner".into())
        ],
    );

    let provider_refuses = Ports {
        refuse_provider: true,
        ..Ports::default()
    };
    assert_eq!(
        provider_refuses
            .routed(true)
            .requirements(&owner, &services)
            .await,
        Err(ServiceConnectionError::Malformed(
            "provider evidence".into()
        ))
    );
    assert_eq!(provider_refuses.take_calls(), [provider_call()]);

    let subscription_missing = Ports {
        refuse_subscription: true,
        ..Ports::default()
    };
    assert_eq!(
        subscription_missing
            .routed(true)
            .requirements(&owner, &services)
            .await,
        Err(ServiceConnectionError::Refused)
    );
    assert_eq!(
        subscription_missing.take_calls(),
        [
            provider_call(),
            Call::SubscriptionRequirement("request-owner".into())
        ]
    );

    assert_eq!(
        ports.routed(false).requirements(&owner, &services).await,
        Err(ServiceConnectionError::Refused)
    );
    assert!(ports.take_calls().is_empty());
    assert_eq!(
        ports.routed(false).requirements(&owner, &[]).await,
        Ok(vec![])
    );
    assert_eq!(
        ports
            .routed(false)
            .requirements(&owner, &[ServiceId::new(SUBSCRIPTION)])
            .await,
        Ok(vec![requirement(
            SUBSCRIPTION,
            ServiceRequirementState::Missing
        )])
    );
    assert_eq!(
        ports.take_calls(),
        [Call::SubscriptionRequirement("request-owner".into())]
    );
}

#[tokio::test]
async fn routed_handoffs_use_the_exact_hosted_id_and_keep_the_owner_and_link() {
    let owner = SubjectId::new("request-owner");
    let subscription = ServiceId::new(SUBSCRIPTION);
    let external = ServiceId::new("cma:codex-subscription-extra");
    let ports = Ports::default();

    assert_eq!(
        ports
            .routed(false)
            .describe_services(&owner, &[subscription.clone(), external.clone()])
            .await,
        Ok(vec![ServiceConnectionMetadata {
            service: subscription.clone(),
            display_name: Some("My Codex subscription".into()),
            connection_mode: ServiceConnectionMode::Hosted,
            setup_url: None,
        }])
    );
    assert_eq!(
        ports
            .routed(true)
            .describe_services(&owner, &[subscription.clone(), ServiceId::new("github")])
            .await,
        Ok(vec![
            ServiceConnectionMetadata {
                service: ServiceId::new("github"),
                display_name: Some("GitHub".into()),
                connection_mode: ServiceConnectionMode::Manual,
                setup_url: Some("https://provider.example/connect".into()),
            },
            ServiceConnectionMetadata {
                service: subscription.clone(),
                display_name: Some("My Codex subscription".into()),
                connection_mode: ServiceConnectionMode::Hosted,
                setup_url: None,
            },
        ])
    );
    assert_eq!(
        ports
            .routed(false)
            .create_handoff(&owner, &external, "refused")
            .await,
        Err(ServiceConnectionError::Refused)
    );
    assert_eq!(
        ports
            .routed(false)
            .handoff_state(&owner, "refused", &external)
            .await,
        Err(ServiceConnectionError::Refused)
    );
    assert_eq!(
        ports
            .routed(false)
            .create_handoff(&owner, &subscription, "owner-intent")
            .await,
        Ok(handoff("hosted-link"))
    );
    assert_eq!(
        ports
            .routed(false)
            .handoff_state(&owner, "hosted-link", &subscription)
            .await,
        Ok(BrokerHandoffState::Satisfied)
    );
    assert_eq!(
        ports
            .routed(true)
            .create_handoff(&owner, &external, "external-intent")
            .await,
        Ok(handoff("provider-link"))
    );
    assert_eq!(
        ports
            .routed(true)
            .handoff_state(&owner, "provider-link", &external)
            .await,
        Ok(BrokerHandoffState::Pending)
    );
    assert_eq!(
        ports.take_calls(),
        [
            Call::ProviderDescription("request-owner".into(), vec![ServiceId::new("github")]),
            Call::SubscriptionStart("request-owner".into(), "owner-intent".into()),
            Call::SubscriptionState("request-owner".into(), "hosted-link".into()),
            Call::ProviderStart(
                "request-owner".into(),
                "cma:codex-subscription-extra".into(),
                "external-intent".into()
            ),
            Call::ProviderState(
                "request-owner".into(),
                "provider-link".into(),
                "cma:codex-subscription-extra".into()
            ),
        ]
    );
}

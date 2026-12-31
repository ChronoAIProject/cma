use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, SystemTime},
};

use cma_connections::{
    github::RepositoryAccess,
    subscription_store::{PendingLogin, SubscriptionRecord, SubscriptionStore},
    BrowserConnections, CodexSubscriptions, ConnectionError, ConnectionTarget, ConnectionTargets,
    SubscriptionError,
};
use layer1_public::rest::SubscriptionKeyStore;
use layer2_core::{
    trigger_domain::{
        BrokerHandoff, BrokerHandoffState, ServiceConnectionBroker, ServiceConnectionError,
        ServiceConnectionMetadata, ServiceConnectionMode, ServiceRequirement,
        ServiceRequirementState,
    },
    AgentId, Caller, ServiceId, SubjectId,
};
use layer3_adapter::codex::CODEX_SUBSCRIPTION_CONNECTION;

struct Keys;

#[async_trait::async_trait]
impl SubscriptionKeyStore for Keys {
    async fn outside_sandboxes(&self, owner: &SubjectId, id: &str, hash: &str) -> bool {
        assert_eq!(owner.as_str(), "owner");
        assert_eq!(hash.len(), 64);
        id == "external"
    }
}

struct Targets {
    stable_reads: Option<usize>,
    reads: AtomicUsize,
}

#[async_trait::async_trait]
impl ConnectionTargets for Targets {
    async fn services(
        &self,
        caller: &Caller,
        selected: &ConnectionTarget,
    ) -> Result<Vec<ServiceId>, ConnectionError> {
        if caller.subject.as_str() != "owner" {
            return Err(ConnectionError::NotFound);
        }
        let Some(stable_reads) = self.stable_reads else {
            return Ok(["api-github", CODEX_SUBSCRIPTION_CONNECTION]
                .map(ServiceId::new)
                .to_vec());
        };
        if *selected != target() {
            return Err(ConnectionError::NotFound);
        }
        let changed = self.reads.fetch_add(1, Ordering::SeqCst) >= stable_reads;
        Ok(["api-drive", "api-github", CODEX_SUBSCRIPTION_CONNECTION]
            .into_iter()
            .filter(|service| !changed || *service != "api-github")
            .map(ServiceId::new)
            .collect())
    }
}

struct Broker;

#[async_trait::async_trait]
impl ServiceConnectionBroker for Broker {
    async fn requirements(
        &self,
        _: &SubjectId,
        _: &[ServiceId],
    ) -> Result<Vec<ServiceRequirement>, ServiceConnectionError> {
        Ok(["api-github", CODEX_SUBSCRIPTION_CONNECTION]
            .map(|service| ServiceRequirement {
                service: ServiceId::new(service),
                state: ServiceRequirementState::Satisfied,
            })
            .to_vec())
    }

    async fn describe_services(
        &self,
        _: &SubjectId,
        services: &[ServiceId],
    ) -> Result<Vec<ServiceConnectionMetadata>, ServiceConnectionError> {
        Ok(services
            .iter()
            .cloned()
            .map(|service| ServiceConnectionMetadata {
                service,
                display_name: Some("GitHub".into()),
                connection_mode: ServiceConnectionMode::Hosted,
                setup_url: None,
            })
            .collect())
    }

    async fn create_handoff(
        &self,
        _: &SubjectId,
        _: &ServiceId,
        intent: &str,
    ) -> Result<BrokerHandoff, ServiceConnectionError> {
        Ok(BrokerHandoff {
            external_id: intent.into(),
            hosted_url: "https://nyx.example/connect/test".into(),
            expires_at: layer2_core::rfc3339_at(SystemTime::now() + Duration::from_secs(600)),
        })
    }

    async fn handoff_state(
        &self,
        _: &SubjectId,
        _: &str,
        _: &ServiceId,
    ) -> Result<BrokerHandoffState, ServiceConnectionError> {
        Ok(BrokerHandoffState::Pending)
    }
}

struct Store(Mutex<SubscriptionRecord>);

#[async_trait::async_trait]
impl SubscriptionStore for Store {
    async fn get(
        &self,
        owner: &SubjectId,
    ) -> Result<Option<SubscriptionRecord>, SubscriptionError> {
        Ok(Some(self.0.lock().unwrap().clone()).filter(|record| record.owner == *owner))
    }

    async fn insert(&self, _: SubscriptionRecord) -> Result<bool, SubscriptionError> {
        Err(SubscriptionError::Unavailable)
    }

    async fn replace(
        &self,
        expected: &SubscriptionRecord,
        next: SubscriptionRecord,
    ) -> Result<bool, SubscriptionError> {
        let mut current = self.0.lock().unwrap();
        if expected.revision != current.revision {
            return Ok(false);
        }
        *current = next;
        Ok(true)
    }
}

fn fixture(
    stable_reads: Option<usize>,
    repository_access: Option<Arc<dyn RepositoryAccess>>,
    scope_check: bool,
) -> Arc<BrowserConnections> {
    let mut record = SubscriptionRecord::empty(SubjectId::new("owner"));
    record.pending = Some(PendingLogin {
        intent: "new-login".into(),
        device: serde_json::from_value(serde_json::json!({
            "login_id": "native-login",
            "verification_url": "https://auth.openai.com/codex/device",
            "user_code": "ABCD-1234",
        }))
        .unwrap(),
        expires_at: SystemTime::now() + Duration::from_secs(600),
        heartbeat_at: SystemTime::now(),
        worker: "test".into(),
        state: BrokerHandoffState::Pending,
    });
    BrowserConnections::new(
        Arc::new(Targets {
            stable_reads,
            reads: AtomicUsize::new(0),
        }),
        Arc::new(Keys),
        Arc::new(Broker),
        CodexSubscriptions::new(Arc::new(Store(Mutex::new(record)))),
        repository_access,
        scope_check,
        false,
    )
}

pub(super) fn target() -> ConnectionTarget {
    ConnectionTarget::Agent {
        id: AgentId("agent".into()),
    }
}

pub(super) fn repository_fixture(
    repository_access: Arc<dyn RepositoryAccess>,
    scope_check: bool,
) -> Arc<BrowserConnections> {
    fixture(None, Some(repository_access), scope_check)
}

pub(crate) fn authorization_fixture() -> Arc<BrowserConnections> {
    changing_authorization_fixture(usize::MAX)
}

/// The Agent stops needing GitHub after `stable_reads` reads of its services.
pub(crate) fn changing_authorization_fixture(stable_reads: usize) -> Arc<BrowserConnections> {
    fixture(Some(stable_reads), None, false)
}

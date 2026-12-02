//! Real Gateway policy refresh and admission for cross-service contract tests.
use super::refresh::{Refresh, Worker};
use crate::{
    auth::CreatorAuthenticator,
    config::{ManagementConfig, ServiceAccountConfig},
    http::ManagementState,
    providers::{ProviderClient, ProviderRegistry},
    records::RecordClient,
    service_auth::ServiceAuth,
};
use cma_runtime_policy::{OperationPolicy, RuntimePolicyReader, SnapshotCell};
use cmaeg_core::{channel::Secret, problem::Problem, seal::MasterKeyRing};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

pub struct RuntimePolicyFixture {
    cell: Arc<SnapshotCell>,
    state: ManagementState,
    worker: Worker,
}

impl RuntimePolicyFixture {
    pub fn start(manager: &str, identity: &str, account: ServiceAccountConfig) -> Self {
        use base64::Engine as _;
        let auth = ServiceAuth::account(identity, account).unwrap();
        let (cell, worker) = Refresh::from_origin(manager, &auth).unwrap().start();
        let provider = ProviderClient::new(
            ProviderRegistry::parse("[]").unwrap(),
            Duration::from_secs(1),
            Duration::from_secs(1),
            1,
        )
        .unwrap()
        .with_runtime_policy(cell.clone());
        let key = base64::engine::general_purpose::STANDARD_NO_PAD.encode([1; 32]);
        let state = ManagementState::new(
            Arc::new(provider),
            Arc::new(RecordClient::new(manager, "unused").unwrap()),
            Arc::new(CreatorAuthenticator::new(manager).unwrap()),
            ManagementConfig {
                public_url: manager.into(),
                console_public_url: None,
                public_api_url: manager.into(),
                public_api_aliases: Vec::new(),
                advertise_public_api_url: true,
                master_keys: Arc::new(MasterKeyRing::parse(&format!("1:{key}")).unwrap()),
                cma_base_url: manager.into(),
                cma_service_token: Secret::new("unused"),
                nyxid_base_url: identity.into(),
                tools_nyxid_slug: "fixture".into(),
            },
            Default::default(),
        );
        Self {
            cell,
            state,
            worker,
        }
    }

    pub fn current(&self) -> OperationPolicy {
        self.cell.for_operation(Instant::now())
    }

    pub fn outbound_admission(&self) -> Result<(), Problem> {
        self.state.outbound_admission()
    }

    pub async fn stop(self) {
        self.worker.stop().await;
    }
}

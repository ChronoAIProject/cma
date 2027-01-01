use std::convert::Infallible;
use std::sync::{Arc, Mutex};

use super::{
    AgentSandboxBackend, HostedControlTransport, ProviderHostedBackend, RuntimeBackends,
    RuntimeRoutingStore,
};
use crate::agent_sandbox::native::{AgentSandboxClient, AgentSandboxConfig};
use crate::codex::{CodexAdapter, CodexSandboxSpec};
use crate::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxOwnerChallenge, SandboxOwnerConfirmation,
    SandboxTransportOwner, OWNER_PROTOCOL_VERSION, SANDBOX_RECEIVER_LEASE_MS,
};
use crate::provider::SandboxClient;
use crate::wire::{v4::RuntimeIdentity, RequestFrame, ResponseFrame};
use crate::{Result, RuntimeHandle, SandboxAdapter};

struct ExistingRuntimeRoutes;

#[async_trait::async_trait]
impl RuntimeRoutingStore for ExistingRuntimeRoutes {
    async fn select(&self, _: &str, _: u64, _: bool) -> Result<bool> {
        panic!("an ownership exchange must use the original provider")
    }
}

struct Transport {
    handle: RuntimeHandle,
    owner: SandboxTransportOwner,
    nonce: &'static str,
    calls: Mutex<Vec<&'static str>>,
}

impl Transport {
    fn new(handle: &str, nonce: &'static str) -> Self {
        Self {
            handle: RuntimeHandle::new(handle),
            owner: SandboxTransportOwner {
                protocol: OWNER_PROTOCOL_VERSION,
                runtime: RuntimeIdentity {
                    sandbox_id: "fixture-sandbox".into(),
                    generation: 3,
                    boot_id: "fixture-boot".into(),
                    home_identity: "a".repeat(43),
                },
                instance_id: "fixture-member".into(),
                epoch: 7,
            },
            nonce,
            calls: Mutex::default(),
        }
    }
}

#[async_trait::async_trait]
impl HostedControlTransport for Transport {
    async fn challenge_sandbox_owner(
        &self,
        handle: &RuntimeHandle,
        owner: &SandboxTransportOwner,
        startup_receiver: bool,
    ) -> Result<SandboxOwnerChallenge> {
        assert_eq!(handle, &self.handle);
        assert_eq!(owner, &self.owner);
        assert!(startup_receiver);
        self.calls.lock().unwrap().push("challenge");
        Ok(SandboxOwnerChallenge {
            owner: owner.clone(),
            nonce: self.nonce.into(),
            valid_for_ms: SANDBOX_RECEIVER_LEASE_MS,
        })
    }

    async fn confirm_sandbox_owner(
        &self,
        handle: &RuntimeHandle,
        confirmation: &SandboxOwnerConfirmation,
    ) -> Result<SandboxOwnerAcknowledgement> {
        assert_eq!(handle, &self.handle);
        assert_eq!(confirmation.owner, self.owner);
        assert_eq!(confirmation.nonce, self.nonce);
        self.calls.lock().unwrap().push("confirm");
        Ok(SandboxOwnerAcknowledgement {
            owner: confirmation.owner.clone(),
        })
    }

    async fn exchange(&self, _: &RuntimeHandle, _: RequestFrame) -> Result<ResponseFrame> {
        panic!("ownership must use the dedicated transport methods")
    }

    async fn retire(&self, _: &RuntimeHandle) -> Result<()> {
        panic!("an ownership exchange cannot retire the runtime")
    }
}

fn routed_adapter() -> (CodexAdapter, [Arc<Transport>; 2]) {
    let native = Arc::new(Transport::new("agent-sandbox:fixture:uid", "native-nonce"));
    let retained = Arc::new(Transport::new("retained-runtime", "retained-nonce"));
    let api = tower::service_fn(
        |_: http::Request<kube::client::Body>| -> std::future::Ready<
            std::result::Result<http::Response<kube::client::Body>, Infallible>,
        > { panic!("the backend must forward directly to its configured transport") },
    );
    let client = AgentSandboxClient::new(
        kube::Client::new(api, "fixture"),
        AgentSandboxConfig {
            namespace: "fixture".into(),
            deployment: "fixture".into(),
            runtime_class: None,
            service_account: "fixture".into(),
            image_pull_secrets: vec![],
            template_network_policy: None,
            template_fs_group_change_policy: None,
            native_claim_guard_enabled: false,
            native_resume_placement_enabled: false,
            runtime_startup_breaker_enabled: false,
            control_key: "fixture".repeat(8),
        },
        "fixture",
    )
    .unwrap();
    let retained_backend = ProviderHostedBackend::new(
        SandboxClient::new("http://unused.invalid", "fixture"),
        retained.clone(),
        "fixture",
    )
    .unwrap();
    let router = RuntimeBackends {
        agent_sandbox: Some(Arc::new(AgentSandboxBackend::new(client, native.clone()))),
        opensandbox: Some(Arc::new(retained_backend)),
        allocate_agent_sandbox: true,
        routing: Arc::new(ExistingRuntimeRoutes),
        home_routes: None,
    };
    (
        CodexAdapter::new(Arc::new(router), CodexSandboxSpec::default()),
        [native, retained],
    )
}

#[tokio::test]
async fn sandbox_owner_challenge_reaches_each_configured_provider_transport() {
    let (adapter, transports) = routed_adapter();
    for transport in transports {
        let challenge = adapter
            .challenge_sandbox_owner(&transport.handle, &transport.owner, true)
            .await
            .unwrap_or_else(|error| panic!("challenge for {}: {error}", transport.handle.0));
        assert_eq!(challenge.owner, transport.owner);
        assert_eq!(challenge.nonce, transport.nonce);
        assert_eq!(challenge.valid_for_ms, SANDBOX_RECEIVER_LEASE_MS);
        assert_eq!(*transport.calls.lock().unwrap(), ["challenge"]);
    }
}

#[tokio::test]
async fn sandbox_owner_confirmation_reaches_each_configured_provider_transport() {
    let (adapter, transports) = routed_adapter();
    for transport in transports {
        let confirmation = SandboxOwnerConfirmation {
            owner: transport.owner.clone(),
            nonce: transport.nonce.into(),
        };
        let acknowledged = adapter
            .confirm_sandbox_owner(&transport.handle, &confirmation)
            .await
            .unwrap_or_else(|error| panic!("confirmation for {}: {error}", transport.handle.0));
        assert_eq!(acknowledged.owner, transport.owner);
        assert_eq!(*transport.calls.lock().unwrap(), ["confirm"]);
    }
}

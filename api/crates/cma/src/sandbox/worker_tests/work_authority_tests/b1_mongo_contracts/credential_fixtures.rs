//! Credential maintenance fixtures shared by the B1 Mongo contract tests.
//!
//! An active credential receiver that confirms runtime custody, and an adapter
//! that delivers exactly one rotation while checking the durable maintenance grant.

use crate::agent_manager::takeover::{ConfirmedSandboxReceiver, SandboxOperationAuthority};
use crate::sandbox::worker::credential_rotation::CredentialReceiverProof;
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::sandbox::worker::SandboxReceiverCustody;
use layer2_core::agent_ownership::WorkScope;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use layer3_adapter::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxTransportOwner, OWNER_PROTOCOL_VERSION,
};
use layer3_adapter::wire::v4::{
    RotateCredentialReceipt, RotateCredentialRequest, RotateCredentialResponse, RuntimeIdentity,
};
use mongodb::bson::{self, doc};

#[derive(Default)]
pub(super) struct ActiveCredentialReceiver {
    pub(super) stale: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

#[async_trait::async_trait]
impl SandboxReceiverCustody for ActiveCredentialReceiver {
    async fn confirm_operation(
        &self,
        _: &WorkScope<'_>,
        _: &OperationContext,
    ) -> Result<Option<SandboxOperationAuthority>, SandboxStoreError> {
        panic!("credential maintenance must not claim a Sandbox lifecycle operation");
    }

    async fn confirm_active_credential_receiver(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
        owner_epoch: u64,
    ) -> Result<Option<CredentialReceiverProof>, SandboxStoreError> {
        assert_eq!(scope.member_instance_id, "fixture-member");
        assert!(matches!(owner_epoch, 0 | 2));
        let binding = sandbox.runtime.as_ref().unwrap();
        let runtime = RuntimeIdentity {
            sandbox_id: sandbox.id.to_string(),
            generation: binding.provision_generation.unwrap()
                - u64::from(self.stale.load(std::sync::atomic::Ordering::Relaxed)),
            boot_id: binding.boot_id.clone().unwrap(),
            home_identity: "h".repeat(43),
        };
        // The confirmation acknowledges this member as the Sandbox owner.
        let acknowledgement = SandboxOwnerAcknowledgement {
            owner: SandboxTransportOwner {
                protocol: OWNER_PROTOCOL_VERSION,
                runtime: runtime.clone(),
                instance_id: scope.member_instance_id.to_owned(),
                epoch: 2,
            },
        };
        Ok(Some(CredentialReceiverProof {
            runtime,
            owner_epoch: 2,
            receiver: ConfirmedSandboxReceiver {
                handle: layer3_adapter::RuntimeHandle::new(&binding.runtime_id),
                acknowledgement,
                valid_until: tokio::time::Instant::now() + std::time::Duration::from_secs(5),
                lease: layer3_adapter::owner_protocol::SandboxReceiverLease::Standard,
            },
        }))
    }
}

pub(super) struct CredentialDeliveryAdapter {
    rows: mongodb::Collection<bson::Document>,
    pub(super) calls: std::sync::atomic::AtomicUsize,
}

impl CredentialDeliveryAdapter {
    pub(super) fn new(rows: mongodb::Collection<bson::Document>) -> Self {
        Self {
            rows,
            calls: 0.into(),
        }
    }
}

#[async_trait::async_trait]
impl layer3_adapter::SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes> for CredentialDeliveryAdapter {
    fn capabilities(&self) -> layer3_adapter::AdapterCapabilities {
        Default::default()
    }

    async fn provision(
        &self,
        _: &layer3_adapter::SandboxSpec,
    ) -> layer3_adapter::Result<layer3_adapter::RuntimeHandle> {
        panic!("credential maintenance must retain the existing runtime");
    }

    async fn resources(
        &self,
        _: &layer3_adapter::RuntimeHandle,
    ) -> layer3_adapter::Result<layer3_adapter::ResourceReading> {
        panic!("credential maintenance uses confirmed receiver custody");
    }

    async fn teardown(&self, _: &layer3_adapter::RuntimeHandle) -> layer3_adapter::Result<()> {
        panic!("credential maintenance must retain the existing runtime");
    }

    async fn reconnect_agent(
        &self,
        _: &layer3_adapter::RuntimeHandle,
        _: u64,
        _: &layer3_adapter::AgentOpenRequest,
        _retained_settings: layer3_adapter::RetainedAgentSettings,
        _: &str,
        _: tokio::sync::mpsc::Sender<layer3_adapter::ConversationUpdate>,
    ) -> layer3_adapter::Result<layer3_adapter::ConversationChannel> {
        panic!("credential maintenance must not reconnect an agent");
    }

    async fn rotate_credential(
        &self,
        handle: &layer3_adapter::RuntimeHandle,
        request: &RotateCredentialRequest,
    ) -> layer3_adapter::Result<RotateCredentialResponse> {
        self.calls
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let runtime = &request.provenance.as_ref().unwrap().runtime;
        assert_eq!(handle.0, "credential-test-runtime");
        // The runtime admits a Sandbox-owned rotation only from the owner it
        // acknowledged, which the transport presents as its ownership header.
        let owner = layer3_adapter::hosted::matching_sandbox_owner(handle, runtime)?
            .expect("an active rotation presents its acknowledged Sandbox owner");
        assert_eq!(
            (owner.instance_id.as_str(), owner.epoch),
            ("fixture-member", 2)
        );
        assert_eq!(runtime.generation, 3);
        assert_eq!(runtime.boot_id, "b".repeat(32));
        let row = self
            .rows
            .find_one(doc! { "_id": &runtime.sandbox_id })
            .await
            .unwrap()
            .unwrap();
        let generation =
            assert_custody_generation(request.request.credential.custody_generation, &row);
        let grant = row.get_document("credential_maintenance").unwrap();
        assert_eq!(grant.get_str("member").unwrap(), "fixture-member");
        assert_eq!(grant.get_i64("owner_epoch").unwrap(), 2);
        let keys = layer2_core::DeterministicKeyTree::new(
            &runtime.sandbox_id,
            format!("credential-maintenance:{generation}"),
            request.authority_fence,
        );
        assert_eq!(
            request.request.rt_op_id,
            keys.supervisor_operation_key("rotate_credential").as_str(),
        );
        Ok(RotateCredentialResponse::new(
            request.authority_fence,
            RotateCredentialReceipt {
                rt_op_id: request.request.rt_op_id.clone(),
                installed: true,
            },
        ))
    }
}

fn assert_custody_generation(requested: Option<u64>, row: &bson::Document) -> u64 {
    let generation = row
        .get_document("record")
        .unwrap()
        .get_document("credential")
        .unwrap()
        .get_document("pending")
        .unwrap()
        .get_i64("generation")
        .unwrap();
    let expected =
        u64::try_from(generation).expect("persisted custody generation must be nonnegative");
    assert_eq!(requested, Some(expected));
    expected
}

#[test]
fn custody_generation_matches_the_persisted_credential() {
    let row = doc! {"record": {"credential": {"pending": {"generation": 2_i64}}}};
    assert_eq!(assert_custody_generation(Some(2), &row), 2);
}

#[test]
#[should_panic(expected = "persisted custody generation must be nonnegative")]
fn absent_custody_does_not_match_a_negative_generation() {
    let row = doc! {"record": {"credential": {"pending": {"generation": -1_i64}}}};
    assert_custody_generation(None, &row);
}

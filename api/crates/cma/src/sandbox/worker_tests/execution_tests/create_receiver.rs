use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use futures_util::future::BoxFuture;

use layer2_core::agent_ownership::{
    ConfirmedMembership, Member, Membership, MembershipUpdate, WorkScope, PROTOCOL_VERSION,
};
use layer2_core::sandbox::SandboxStoreError;
use layer3_adapter::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxTransportOwner, OWNER_PROTOCOL_VERSION,
};
use layer3_adapter::wire::v4::RuntimeIdentity;
use layer3_adapter::RuntimeHandle;
use tokio::time::Instant;

use crate::agent_manager::shard_router::DispatchRouting;
use crate::agent_manager::takeover::{ConfirmedSandboxReceiver, SandboxOperationAuthority};
use crate::sandbox::credential::ManagedSandboxCredentials;
use crate::sandbox::worker::fenced_timeout::{OperationContext, PhaseBError};
use crate::sandbox::worker::native_create::{ColdCreateReceipt, PreparedCreateReceipt};
use crate::sandbox::worker::{with_fixture_receiver_scope, SandboxReceiverCustody, SandboxWorker};
use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};

impl SandboxWorker {
    pub(in crate::sandbox) fn execute_cold_create_in_fixture_scope<'a>(
        &'a self,
        store: &'a MongoSandboxStore,
        credentials: Option<&'a ManagedSandboxCredentials>,
        custody: &'a MongoSandboxCredentialStore,
        claim: &'a OperationContext,
    ) -> BoxFuture<'a, Result<ColdCreateReceipt, PhaseBError>> {
        // Keep the cold Bootstrap future out of the nested receiver scope frames.
        let effect = Box::pin(self.execute_cold_create(store, credentials, custody, claim));
        Box::pin(with_create_fixture_receiver(store, claim, effect))
    }

    pub(in crate::sandbox) fn execute_prepared_create_in_fixture_scope<'a>(
        &'a self,
        store: &'a MongoSandboxStore,
        credentials: &'a ManagedSandboxCredentials,
        custody: &'a MongoSandboxCredentialStore,
        claim: &'a OperationContext,
    ) -> BoxFuture<'a, Result<PreparedCreateReceipt, PhaseBError>> {
        // Build the prepared Create future in this synchronous frame and pin it,
        // so neither the caller nor the receiver scope reserves it by value.
        let effect = Box::pin(self.execute_prepared_create(store, credentials, custody, claim));
        Box::pin(with_create_fixture_receiver(store, claim, effect))
    }
}

struct CreateFixtureReceiver {
    store: MongoSandboxStore,
    slow_reply: Option<Arc<std::sync::atomic::AtomicBool>>,
}

#[async_trait::async_trait]
impl SandboxReceiverCustody for CreateFixtureReceiver {
    async fn confirm_operation(
        &self,
        scope: &WorkScope<'_>,
        claim: &OperationContext,
    ) -> Result<Option<SandboxOperationAuthority>, SandboxStoreError> {
        assert_eq!(scope.member_instance_id, claim.lease.owner_member);
        // The data reply can be healthy even when a concurrent ownership
        // exchange cannot finish. The numbered operation remains live in Mongo.
        if self
            .slow_reply
            .as_ref()
            .is_some_and(|held| held.load(std::sync::atomic::Ordering::SeqCst))
        {
            return Ok(None);
        }
        let Some(parent) = self.store.read_executing_create(claim).await? else {
            return Ok(None);
        };
        let Some(binding) = parent.runtime.as_ref() else {
            return Ok(None);
        };
        let Some(boot_id) = binding.boot_id.as_ref().filter(|_| binding.valid_boot_id()) else {
            return Ok(None);
        };
        let Some(home) = parent.lifecycle.home.and_then(|home| home.attachment()) else {
            return Ok(None);
        };
        if binding.provision_generation != Some(claim.runtime_generation) {
            return Ok(None);
        }
        let home_identity = home
            .identity()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let owner = SandboxTransportOwner {
            protocol: OWNER_PROTOCOL_VERSION,
            runtime: RuntimeIdentity {
                sandbox_id: parent.id.to_string(),
                generation: claim.runtime_generation,
                home_identity,
                boot_id: boot_id.clone(),
            },
            instance_id: claim.lease.owner_member.clone(),
            epoch: claim.owner_epoch,
        };
        Ok(Some(SandboxOperationAuthority::Receiver(
            ConfirmedSandboxReceiver {
                refused: Default::default(),
                handle: RuntimeHandle::new(&binding.runtime_id),
                acknowledgement: SandboxOwnerAcknowledgement { owner },
            },
        )))
    }
}

async fn with_create_fixture_receiver<F: Future>(
    store: &MongoSandboxStore,
    claim: &OperationContext,
    effect: F,
) -> F::Output {
    with_receiver_during_bootstrap(store, claim, None, effect).await
}

pub(super) async fn with_receiver_during_bootstrap<F: Future>(
    store: &MongoSandboxStore,
    claim: &OperationContext,
    slow_reply: Option<Arc<std::sync::atomic::AtomicBool>>,
    effect: F,
) -> F::Output {
    let member = claim.lease.owner_member.clone();
    let (router, routing) = DispatchRouting::standalone(member.clone());
    let now = Instant::now();
    let duration = Duration::from_secs(120);
    router
        .replace_membership(
            &MembershipUpdate::Confirmed(ConfirmedMembership {
                sequence: 1,
                routing_generation: 1,
                membership: Membership {
                    now_ms: 0,
                    members: vec![Member {
                        instance_id: member,
                        protocol: PROTOCOL_VERSION,
                        relay_address: "http://example.invalid".into(),
                        expires_at_ms: 120_000,
                        draining: false,
                        owned_agents: 0,
                        max_owned_agents: 1,
                    }],
                },
                sample_started_at: now,
                valid_until: now + duration,
            }),
            now,
        )
        .unwrap();
    with_fixture_receiver_scope(
        Arc::new(store.clone()),
        claim,
        routing,
        Arc::new(CreateFixtureReceiver {
            store: store.clone(),
            slow_reply,
        }),
        None,
        effect,
    )
    .await
    .expect("Create fixture scope must load its durable claim")
    .expect("Create fixture placement must remain current")
}

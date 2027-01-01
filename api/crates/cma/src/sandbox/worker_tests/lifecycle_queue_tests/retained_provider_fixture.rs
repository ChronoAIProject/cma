use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use crate::agent_manager::shard_router::DispatchRouting;
use crate::agent_manager::takeover::{ConfirmedSandboxReceiver, SandboxOperationAuthority};
use crate::sandbox::worker::fenced_timeout::{OperationContext, QuiescenceTarget};
use crate::sandbox::worker::{with_fixture_receiver_scope, SandboxReceiverCustody};
use crate::store::MongoSandboxStore;
use layer2_core::agent_ownership::{
    ConfirmedMembership, Member, Membership, MembershipUpdate, WorkScope, PROTOCOL_VERSION,
};
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::SandboxStoreError;
use layer3_adapter::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxTransportOwner, OWNER_PROTOCOL_VERSION,
};
use layer3_adapter::wire::v4::RuntimeIdentity;
use layer3_adapter::{RetainedStartupPolicyPredecessor, RuntimeHandle};
use tokio::time::Instant;

pub(in crate::sandbox::worker_tests) fn retained_fixture_scope<'a, F: Future + 'a>(
    store: &'a MongoSandboxStore,
    claim: &'a OperationContext,
    provider_version: &'a str,
    effect: F,
) -> impl Future<Output = F::Output> + 'a {
    retained_fixture_scope_with_validity(
        store,
        claim,
        Some(provider_version),
        Duration::from_secs(1),
        effect,
    )
}

pub(super) async fn retained_fixture_scope_with_validity<F: Future>(
    store: &MongoSandboxStore,
    claim: &OperationContext,
    provider_version: Option<&str>,
    valid_for: Duration,
    effect: F,
) -> F::Output {
    let store = Arc::new(store.clone());
    let (router, routing) = DispatchRouting::standalone(claim.lease.owner_member.clone());
    let now = Instant::now();
    router
        .replace_membership(
            &MembershipUpdate::Confirmed(ConfirmedMembership {
                sequence: 1,
                routing_generation: 1,
                membership: Membership {
                    now_ms: 0,
                    members: vec![Member {
                        instance_id: claim.lease.owner_member.clone(),
                        protocol: PROTOCOL_VERSION,
                        relay_address: "http://example.invalid".into(),
                        expires_at_ms: 120_000,
                        draining: false,
                        owned_agents: 0,
                        max_owned_agents: 1,
                    }],
                },
                sample_started_at: now,
                valid_until: now + Duration::from_secs(120),
            }),
            now,
        )
        .unwrap();
    let stopped = if let (MajorOpKind::ReviveSandbox, Some(provider_version)) =
        (claim.lease.op_kind, provider_version)
    {
        store
            .read_revive_unlaunched_source(claim)
            .await
            .unwrap()
            .map(|sandbox| {
                let home = sandbox
                    .lifecycle
                    .home
                    .as_ref()
                    .unwrap()
                    .attachment()
                    .unwrap();
                let source = sandbox.retained_runtime_binding().unwrap();
                RetainedStartupPolicyPredecessor {
                    uid: home
                        .receipt
                        .native_authority
                        .as_ref()
                        .unwrap()
                        .sandbox_uid
                        .clone(),
                    resource_version: provider_version.into(),
                    request_sha256: "a".repeat(64),
                    home_identity: home.identity().unwrap(),
                    image: source.runtime_version.clone(),
                    generation: source.provision_generation.unwrap(),
                    journal_recovery: false,
                }
            })
    } else {
        None
    };
    let custody = Arc::new(TimedRetainedFixtureReceiver {
        store: store.clone(),
        valid_for,
    });
    with_fixture_receiver_scope(store, claim, routing, custody, stopped, effect)
        .await
        .unwrap()
        .expect("fixture must acquire exact placement")
}

/// Direct batch fixtures start after a synthetic provider Resume. Reserve
/// its original exact permit so receiver confirmation exercises production.
pub(in crate::sandbox::worker_tests) fn retained_dispatch_fixture_scope<'a, F: Future + 'a>(
    store: &'a MongoSandboxStore,
    claim: &'a OperationContext,
    effect: F,
) -> impl Future<Output = F::Output> + 'a {
    retained_dispatch_fixture_scope_with_validity(store, claim, Duration::from_secs(1), effect)
}

/// Same as `retained_dispatch_fixture_scope`, with a caller-specified receiver
/// confirmation window for scenarios that hold the reply past a short lease.
pub(in crate::sandbox::worker_tests) async fn retained_dispatch_fixture_scope_with_validity<
    F: Future,
>(
    store: &MongoSandboxStore,
    claim: &OperationContext,
    valid_for: Duration,
    effect: F,
) -> F::Output {
    if let Some(sandbox) = store.read_revive_unlaunched_source(claim).await.unwrap() {
        record_resume_permit(store, claim, &sandbox).await;
    }
    retained_fixture_scope_with_validity(store, claim, Some("fixture-version"), valid_for, effect)
        .await
}

async fn record_resume_permit(
    store: &MongoSandboxStore,
    claim: &OperationContext,
    sandbox: &layer2_core::sandbox::Sandbox,
) {
    use crate::sandbox::worker::fenced_timeout::Confirmed;
    use layer3_adapter::{RuntimeTransitionAction, RuntimeTransitionPermit};

    let source = sandbox.retained_runtime_binding().unwrap();
    let native = sandbox
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .receipt
        .as_ref()
        .unwrap()
        .native_authority
        .as_ref()
        .unwrap();
    let permit = RuntimeTransitionPermit {
        runtime: RuntimeHandle(source.runtime_id.clone()),
        generation: source.provision_generation.unwrap(),
        controller_uid: native.sandbox_uid.clone(),
        resource_version: "fixture-version".into(),
        operation_id: claim
            .keys()
            .supervisor_operation_key("revive.resume")
            .to_string(),
        action: RuntimeTransitionAction::Resume,
    };
    assert_eq!(
        store
            .retained_transition_permit(claim, sandbox, Some(&permit))
            .await
            .unwrap(),
        Confirmed::Applied(Some(permit)),
    );
}

/// Complete the synthetic Resume before racing batch dispatch against a peer.
/// The replacement authenticates the original owner on its retained Home.
pub(in crate::sandbox::worker_tests) async fn bind_reopen_fixture(
    store: &MongoSandboxStore,
    sandbox: &layer2_core::sandbox::Sandbox,
) -> RuntimeIdentity {
    use crate::dependency_test_support::owner_epoch_contract::{owner, replacement};
    use cma_core_store::sandbox_transactions::receiver_incarnation::ReceiverIncarnationTarget;
    use layer3_adapter::owner_protocol::{SandboxOwnerRecord, SandboxOwnerWatermark};

    let claim = store
        .read_admitted_sandbox_operation(
            &sandbox.id,
            layer2_core::sandbox_shard_id(sandbox.id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    let source = sandbox.retained_runtime_binding().unwrap();
    let previous = owner(sandbox, &claim.lease.owner_member, 1, source);
    let receiver = replacement(&previous, claim.owner_epoch, claim.runtime_generation).runtime;
    let reservation = store
        .reserve_receiver_incarnation(
            &claim,
            ReceiverIncarnationTarget {
                revision: sandbox.revision,
                runtime_id: &source.runtime_id,
                generation: receiver.generation,
                home_identity: &receiver.home_identity,
            },
        )
        .await
        .unwrap();
    record_resume_permit(store, &claim, sandbox).await;
    let watermark = SandboxOwnerWatermark {
        receiver: receiver.clone(),
        record: SandboxOwnerRecord::Present {
            owner: previous,
            retired: false,
        },
    };
    let bound = store
        .bind_receiver_incarnation(
            &claim,
            &reservation,
            &source.runtime_id,
            &receiver,
            Some(&watermark),
        )
        .await
        .unwrap();
    assert_eq!(bound.runtime, receiver);
    assert!(bound.epoch > 1);
    receiver
}

pub(super) struct RetainedFixtureReceiver {
    pub(super) store: Arc<MongoSandboxStore>,
}

struct TimedRetainedFixtureReceiver {
    store: Arc<MongoSandboxStore>,
    valid_for: Duration,
}

async fn confirm_fixture_operation(
    store: &MongoSandboxStore,
    valid_for: Duration,
    scope: &WorkScope<'_>,
    claim: &OperationContext,
) -> Result<Option<SandboxOperationAuthority>, SandboxStoreError> {
    if scope.member_instance_id != claim.lease.owner_member {
        return Ok(None);
    }
    let (handle, generation, home_identity, boot_id) = match &claim.quiescence_target {
        QuiescenceTarget::RetainedRuntime {
            runtime_id,
            boot_id,
            home_identity,
        } => (
            RuntimeHandle(runtime_id.clone()),
            claim.runtime_generation,
            home_identity.clone(),
            boot_id.clone(),
        ),
        QuiescenceTarget::Allocation { .. }
            if claim.lease.op_kind == MajorOpKind::ReviveSandbox =>
        {
            let Some(dispatch) = store.read_revive_receiver_dispatch(claim).await? else {
                return Ok(None);
            };
            (
                RuntimeHandle(dispatch.runtime_id),
                claim.runtime_generation,
                dispatch.home_identity,
                dispatch.boot_id,
            )
        }
        _ => return Ok(None),
    };
    Ok(Some(SandboxOperationAuthority::Receiver(
        ConfirmedSandboxReceiver {
            handle,
            acknowledgement: SandboxOwnerAcknowledgement {
                owner: SandboxTransportOwner {
                    protocol: OWNER_PROTOCOL_VERSION,
                    runtime: RuntimeIdentity {
                        sandbox_id: claim.sandbox_id.to_string(),
                        generation,
                        home_identity,
                        boot_id,
                    },
                    epoch: claim.owner_epoch,
                    instance_id: claim.lease.owner_member.clone(),
                },
            },
            valid_until: Instant::now() + valid_for,
            lease: layer3_adapter::owner_protocol::SandboxReceiverLease::Standard,
        },
    )))
}

#[async_trait::async_trait]
impl SandboxReceiverCustody for RetainedFixtureReceiver {
    async fn confirm_operation(
        &self,
        scope: &WorkScope<'_>,
        claim: &OperationContext,
    ) -> Result<Option<SandboxOperationAuthority>, SandboxStoreError> {
        confirm_fixture_operation(&self.store, Duration::from_secs(1), scope, claim).await
    }
}

#[async_trait::async_trait]
impl SandboxReceiverCustody for TimedRetainedFixtureReceiver {
    async fn confirm_operation(
        &self,
        scope: &WorkScope<'_>,
        claim: &OperationContext,
    ) -> Result<Option<SandboxOperationAuthority>, SandboxStoreError> {
        confirm_fixture_operation(&self.store, self.valid_for, scope, claim).await
    }
}

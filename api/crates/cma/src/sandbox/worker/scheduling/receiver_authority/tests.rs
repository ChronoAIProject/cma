use super::*;
use crate::agent_manager::shard_router::{preferred_member, ShardRouter};
use crate::agent_manager::takeover::receiver_gate_port::{GateEvent, ReceiverGatePort};
use crate::agent_manager::takeover::SandboxEpochReceiver;
use crate::sandbox::worker::fenced_timeout::OperationResource;
use layer2_core::agent_ownership::{
    ConfirmedMembership, Member, Membership, MembershipUpdate, PROTOCOL_VERSION,
};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer3_adapter::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxOwnerConfirmation, SandboxTransportOwner,
    OWNER_PROTOCOL_VERSION, SANDBOX_RECEIVER_LEASE_MS,
};
use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

tokio::task_local! {
    static REPLAY_OBSERVER: Box<dyn Fn(ReplayEvent)>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ReplayEvent {
    Placement(bool),
    SuspendRead,
    ResumeRead,
}

pub(super) fn observe_replay(event: ReplayEvent) {
    let _ = REPLAY_OBSERVER.try_with(|observe| observe(event));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_replay_rechecks_placement_only_after_the_exact_action_permit() {
    use crate::agent_manager::takeover::{DurableSandboxReceiverCustody, MongoOperationGrant};
    use crate::sandbox::worker::lifecycle::provider_replay_authorized;
    use crate::store::sandbox_maintenance::mongo_integration_tests::database;
    use layer3_adapter::{RuntimeTransitionAction, RuntimeTransitionPermit};
    use ReplayEvent::{Placement, ResumeRead, SuspendRead};

    let (client, name, store) = database().await;
    let store = Arc::new(store);
    for (action, op_kind, read) in [
        (
            RuntimeTransitionAction::Suspend,
            MajorOpKind::PauseSandbox,
            SuspendRead,
        ),
        (
            RuntimeTransitionAction::Resume,
            MajorOpKind::ReviveSandbox,
            ResumeRead,
        ),
    ] {
        let permit = RuntimeTransitionPermit {
            runtime: RuntimeHandle::new("fixture-runtime"),
            generation: 1,
            controller_uid: "fixture-controller".into(),
            resource_version: "fixture-version".into(),
            operation_id: "fixture-transition".into(),
            action,
        };
        let mut changed = permit.clone();
        changed.resource_version = "other-version".into();
        let (matching_route, other_route) = match action {
            RuntimeTransitionAction::Suspend => (
                ProviderReplay::Pause(permit.clone()),
                ProviderReplay::Revive(permit.clone()),
            ),
            RuntimeTransitionAction::Resume => (
                ProviderReplay::Revive(permit.clone()),
                ProviderReplay::Pause(permit.clone()),
            ),
        };
        for (stored, presented, withdraw, allowed, checks) in [
            (None, &permit, false, false, &[Placement(true), read][..]),
            (
                Some(other_route),
                &permit,
                false,
                false,
                &[Placement(true), read][..],
            ),
            (
                Some(matching_route.clone()),
                &changed,
                false,
                false,
                &[Placement(true), read][..],
            ),
            (
                Some(matching_route.clone()),
                &permit,
                false,
                true,
                &[Placement(true), read, Placement(true)][..],
            ),
            (
                Some(matching_route),
                &permit,
                true,
                false,
                &[Placement(true), read, Placement(false)][..],
            ),
        ] {
            let (router, routing) = DispatchRouting::fixture_router("a");
            publish_placement(&router, 1, &["a"]);
            let candidate = claimed_by_a(&routing);
            let claim = OperationContext {
                sandbox_id: candidate.id.clone(),
                resource: OperationResource::Sandbox,
                lease: ActiveOpLease::successor(
                    None,
                    "fixture-operation".into(),
                    op_kind,
                    "a".into(),
                    1,
                )
                .unwrap(),
                owner_epoch: 1,
                runtime_generation: permit.generation,
                attempt: 0,
                quiescence_target: QuiescenceTarget::RetainedRuntime {
                    runtime_id: permit.runtime.0.clone(),
                    boot_id: "fixture-boot".into(),
                    home_identity: "a".repeat(43),
                },
            };
            let custody = Arc::new(DurableSandboxReceiverCustody::new(
                Arc::new(MongoOperationGrant {
                    store: store.clone(),
                    routing: routing.clone(),
                }),
                Arc::new(ReceiverGatePort::new(permit.runtime.clone())),
            ));
            let scope = ReceiverScope {
                routing,
                candidate,
                claim: claim.clone(),
                store: store.clone(),
                custody,
                stopped: None,
                provider_replay: stored,
                initial_receiver: Arc::default(),
            };
            let observed = Arc::new(std::sync::Mutex::new(Vec::new()));
            let record = observed.clone();
            let result = REPLAY_OBSERVER.sync_scope(
                Box::new(move |event| {
                    record.lock().unwrap().push(event);
                    if withdraw && event == read {
                        router
                            .replace_membership(
                                &MembershipUpdate::Unavailable {
                                    sequence: 2,
                                    routing_generation: 2,
                                },
                                Instant::now(),
                            )
                            .unwrap();
                    }
                }),
                || {
                    RECEIVER_SCOPE
                        .sync_scope(scope, || provider_replay_authorized(&claim, presented))
                },
            );
            assert_eq!(result.unwrap(), allowed, "{action:?}, {checks:?}");
            assert_eq!(observed.lock().unwrap().as_slice(), checks, "{action:?}");
        }
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn expired_effect_authority_never_polls_runtime_io() {
    let expired = run_until(Instant::now(), async {
        panic!("runtime effect polled after expiry");
    })
    .await;
    assert_eq!(expired, None::<()>);
}

#[tokio::test(start_paused = true)]
async fn in_flight_effect_is_dropped_when_authority_expires() {
    let started = Instant::now();
    let valid_until = started + Duration::from_secs(1);
    let output = run_until(valid_until, async {
        tokio::time::sleep(Duration::from_secs(2)).await;
    })
    .await;
    assert_eq!(output, None);
    assert_eq!(Instant::now(), valid_until);
}

#[tokio::test]
async fn missing_receiver_scope_leaves_the_send_unpolled() {
    let ctx = OperationContext {
        sandbox_id: SandboxId("fixture-sandbox".into()),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(
            None,
            "fixture-operation".into(),
            MajorOpKind::ProvisionSandbox,
            "fixture-member".into(),
            1,
        )
        .unwrap(),
        owner_epoch: 1,
        runtime_generation: 1,
        attempt: 0,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "fixture-allocation".into(),
            claim: None,
            controller: None,
        },
    };
    let identity = RuntimeIdentity {
        sandbox_id: ctx.sandbox_id.to_string(),
        generation: 1,
        home_identity: "a".repeat(43),
        boot_id: "fixture-boot".into(),
    };
    let result = with_confirmed_sandbox_receiver(
        &ctx,
        &RuntimeHandle::new("fixture-runtime"),
        &identity,
        async { panic!("send polled without receiver scope") },
    )
    .await
    .unwrap();
    assert_eq!(result, None::<()>);
}

#[tokio::test]
async fn withdrawn_placement_stops_provider_work_after_a_pending_poll() {
    let owns_shard = Cell::new(true);
    let deadline = Instant::now() + Duration::from_secs(10);
    let output = while_placed(|| owns_shard.get().then_some(deadline), async {
        owns_shard.set(false);
        tokio::task::yield_now().await;
        panic!("provider mutation polled after placement withdrawal");
    })
    .await;
    assert_eq!(output, None::<()>);
}

fn fixture_owner(epoch: u64) -> SandboxTransportOwner {
    SandboxTransportOwner {
        protocol: OWNER_PROTOCOL_VERSION,
        runtime: RuntimeIdentity {
            sandbox_id: "fixture-sandbox".into(),
            generation: 1,
            home_identity: "a".repeat(43),
            boot_id: "fixture-boot".into(),
        },
        instance_id: "fixture-member".into(),
        epoch,
    }
}

#[tokio::test(start_paused = true)]
async fn operation_authority_refuses_expired_and_foreign_receivers() {
    let owner = fixture_owner(1);
    let handle = RuntimeHandle::new("fixture-runtime");
    let mut claim = OperationContext {
        sandbox_id: SandboxId(owner.runtime.sandbox_id.clone()),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(
            None,
            "fixture-operation".into(),
            MajorOpKind::PauseSandbox,
            owner.instance_id.clone(),
            1,
        )
        .unwrap(),
        owner_epoch: owner.epoch,
        runtime_generation: owner.runtime.generation,
        attempt: 0,
        quiescence_target: QuiescenceTarget::RetainedRuntime {
            runtime_id: handle.0.clone(),
            boot_id: owner.runtime.boot_id.clone(),
            home_identity: owner.runtime.home_identity.clone(),
        },
    };
    let now = Instant::now();
    let live = now + Duration::from_nanos(1);
    let authority = |owner, handle, valid_until| {
        SandboxOperationAuthority::Receiver(ConfirmedSandboxReceiver {
            handle,
            acknowledgement: SandboxOwnerAcknowledgement { owner },
            valid_until,
            lease: layer3_adapter::owner_protocol::SandboxReceiverLease::Standard,
        })
    };
    assert!(authorizes_operation(
        &claim,
        &authority(owner.clone(), handle.clone(), live)
    ));
    assert!(!authorizes_operation(
        &claim,
        &authority(owner.clone(), handle.clone(), now)
    ));
    assert!(!authorizes_operation(
        &claim,
        &authority(owner.clone(), RuntimeHandle::new(""), live)
    ));
    assert!(!authorizes_operation(
        &claim,
        &authority(owner.clone(), RuntimeHandle::new("other"), live)
    ));
    for changed in [
        SandboxTransportOwner {
            protocol: 0,
            ..owner.clone()
        },
        SandboxTransportOwner {
            epoch: 2,
            ..owner.clone()
        },
        SandboxTransportOwner {
            instance_id: "other".into(),
            ..owner.clone()
        },
        SandboxTransportOwner {
            runtime: RuntimeIdentity {
                sandbox_id: "other".into(),
                ..owner.runtime.clone()
            },
            ..owner.clone()
        },
        SandboxTransportOwner {
            runtime: RuntimeIdentity {
                generation: 2,
                ..owner.runtime.clone()
            },
            ..owner.clone()
        },
        SandboxTransportOwner {
            runtime: RuntimeIdentity {
                boot_id: "other".into(),
                ..owner.runtime.clone()
            },
            ..owner.clone()
        },
        SandboxTransportOwner {
            runtime: RuntimeIdentity {
                home_identity: "b".repeat(43),
                ..owner.runtime.clone()
            },
            ..owner.clone()
        },
    ] {
        assert!(!authorizes_operation(
            &claim,
            &authority(changed, handle.clone(), live)
        ));
    }
    let cold = SandboxOperationAuthority::UndispatchedCreate { valid_until: live };
    assert!(!authorizes_operation(&claim, &cold));
    claim.lease.op_kind = MajorOpKind::ProvisionSandbox;
    claim.quiescence_target = QuiescenceTarget::Allocation {
        allocation_id: "fixture-allocation".into(),
        claim: None,
        controller: None,
    };
    assert!(authorizes_operation(&claim, &cold));
    assert!(!authorizes_operation(
        &claim,
        &SandboxOperationAuthority::UndispatchedCreate { valid_until: now }
    ));
    if let QuiescenceTarget::Allocation { claim: pinned, .. } = &mut claim.quiescence_target {
        *pinned = Some(
            cma_operation_runner::fenced_timeout::ProviderObjectVersion {
                uid: "fixture-uid".into(),
                resource_version: "1".into(),
            },
        );
    }
    assert!(!authorizes_operation(&claim, &cold));
}

async fn confirm_on_port(
    port: &ReceiverGatePort,
    handle: &RuntimeHandle,
    owner: &SandboxTransportOwner,
) -> ConfirmedSandboxReceiver {
    let started = Instant::now();
    let challenge = port.challenge(handle, owner, false).await.unwrap();
    let valid_until = started + Duration::from_millis(SANDBOX_RECEIVER_LEASE_MS);
    let acknowledgement = port
        .confirm(
            handle,
            &SandboxOwnerConfirmation {
                owner: owner.clone(),
                nonce: challenge.nonce,
            },
        )
        .await
        .unwrap();
    ConfirmedSandboxReceiver {
        handle: handle.clone(),
        acknowledgement,
        valid_until,
        lease: layer3_adapter::owner_protocol::SandboxReceiverLease::Standard,
    }
}

#[tokio::test(start_paused = true)]
async fn refused_receiver_send_emits_no_dispatch_witness() {
    let now = Instant::now();
    let handle = RuntimeHandle::new("fixture-runtime");
    let other_handle = RuntimeHandle::new("other-runtime");
    for (expires, placed, send_handle) in [
        (now, true, &handle),
        (now + Duration::from_secs(1), false, &handle),
        (now + Duration::from_secs(1), true, &other_handle),
    ] {
        let receiver = ConfirmedSandboxReceiver {
            handle: handle.clone(),
            acknowledgement: SandboxOwnerAcknowledgement {
                owner: fixture_owner(1),
            },
            valid_until: expires,
            lease: layer3_adapter::owner_protocol::SandboxReceiverLease::Standard,
        };
        let placement_reads = Cell::new(0);
        let output = send_while_authorized(
            &receiver,
            send_handle,
            || {
                placement_reads.set(placement_reads.get() + 1);
                placed
            },
            || panic!("refused receiver emitted an acceptance witness"),
            async { panic!("refused receiver polled its effect") },
            |_| async { panic!("refused receiver started a renewal") },
        )
        .await;
        assert_eq!(output, None::<()>);
        assert_eq!(placement_reads.get(), usize::from(send_handle == &handle));
    }

    let receiver = ConfirmedSandboxReceiver {
        handle: handle.clone(),
        acknowledgement: SandboxOwnerAcknowledgement {
            owner: fixture_owner(1),
        },
        valid_until: now + Duration::from_secs(10),
        lease: layer3_adapter::owner_protocol::SandboxReceiverLease::Standard,
    };
    let observations = Cell::new(0);
    let output = send_while_authorized(
        &receiver,
        &handle,
        || {
            assert_eq!(observations.get(), 0);
            observations.set(1);
            true
        },
        || {
            assert_eq!(observations.get(), 1);
            observations.set(2);
        },
        async {
            assert_eq!(observations.get(), 2);
            observations.set(3);
            17u8
        },
        |_| async { panic!("immediate effect unexpectedly renewed its lease") },
    )
    .await;
    assert_eq!(output, Some(17));
    assert_eq!(observations.get(), 3);
}

#[tokio::test(start_paused = true)]
async fn in_flight_renewal_keeps_receiver_effect_alive_past_single_lease() {
    let handle = RuntimeHandle::new("fixture-runtime");
    let owner = fixture_owner(1);
    let port = ReceiverGatePort::new(handle.clone());
    let receiver = confirm_on_port(&port, &handle, &owner).await;
    let started = Instant::now();
    let accepted = AtomicUsize::new(0);
    let renewals = AtomicUsize::new(0);
    let (port_ref, handle_ref, owner_ref, receiver_ref, renewals_ref) =
        (&port, &handle, &owner, &receiver, &renewals);

    let output = send_while_authorized(
        receiver_ref,
        handle_ref,
        || true,
        || {
            accepted.fetch_add(1, Ordering::SeqCst);
        },
        port.effect(
            &owner.runtime,
            "restore_and_reopen_batch",
            Duration::from_millis(1_500),
        ),
        move |previous| async move {
            renewals_ref.fetch_add(1, Ordering::SeqCst);
            let renewed = confirm_on_port(port_ref, handle_ref, owner_ref).await;
            receiver_ref.renewed_deadline_for_test(&renewed, previous, true)
        },
    )
    .await;

    assert!(matches!(output, Some(Ok(()))), "{output:?}");
    assert_eq!(accepted.load(Ordering::SeqCst), 1);
    assert!(
        renewals.load(Ordering::SeqCst) >= 3,
        "expected multiple in-flight renewals, saw {}",
        renewals.load(Ordering::SeqCst)
    );
    assert!(started.elapsed() >= Duration::from_millis(1_500));
    assert_eq!(port.entered(), 1);
    let confirmations: Vec<_> = port
        .events()
        .into_iter()
        .filter_map(|event| match event {
            GateEvent::Confirmed {
                member,
                epoch,
                refresh,
                ..
            } => Some((member, epoch, refresh)),
            GateEvent::Effect { .. } => None,
        })
        .collect();
    assert!(confirmations.len() >= 4, "{confirmations:?}");
    assert_eq!(confirmations[0], ("fixture-member".into(), 1, false));
    assert!(confirmations[1..]
        .iter()
        .all(|confirmation| *confirmation == ("fixture-member".into(), 1, true)));
}

#[tokio::test(start_paused = true)]
async fn failed_in_flight_renewal_promptly_aborts_receiver_effect() {
    let handle = RuntimeHandle::new("fixture-runtime");
    let owner = fixture_owner(1);
    let port = ReceiverGatePort::new(handle.clone());
    let receiver = confirm_on_port(&port, &handle, &owner).await;
    let started = Instant::now();
    let renewals = AtomicUsize::new(0);
    let (port_ref, handle_ref, owner_ref, receiver_ref, renewals_ref) =
        (&port, &handle, &owner, &receiver, &renewals);

    let output = send_while_authorized(
        receiver_ref,
        handle_ref,
        || true,
        || {},
        port.effect(
            &owner.runtime,
            "restore_and_reopen_batch",
            Duration::from_millis(1_500),
        ),
        move |previous| async move {
            let attempt = renewals_ref.fetch_add(1, Ordering::SeqCst) + 1;
            if attempt == 2 {
                // Simulate lost authority / expired operation lease on the second renewal.
                return None;
            }
            let renewed = confirm_on_port(port_ref, handle_ref, owner_ref).await;
            receiver_ref.renewed_deadline_for_test(&renewed, previous, true)
        },
    )
    .await;

    assert!(output.is_none(), "{output:?}");
    assert_eq!(renewals.load(Ordering::SeqCst), 2);
    let elapsed = started.elapsed();
    assert!(elapsed < Duration::from_millis(1_000), "{elapsed:?}");
    assert_eq!(port.entered(), 1);
}

#[tokio::test(start_paused = true)]
async fn validate_renewed_receiver_rejects_mismatched_or_unplaced_authority() {
    let handle = RuntimeHandle::new("fixture-runtime");
    let now = Instant::now();
    let pinned = ConfirmedSandboxReceiver {
        handle: handle.clone(),
        acknowledgement: SandboxOwnerAcknowledgement {
            owner: fixture_owner(1),
        },
        valid_until: now + Duration::from_millis(SANDBOX_RECEIVER_LEASE_MS),
        lease: layer3_adapter::owner_protocol::SandboxReceiverLease::Standard,
    };
    let next_until = now + Duration::from_millis(SANDBOX_RECEIVER_LEASE_MS + 333);
    let matching = ConfirmedSandboxReceiver {
        handle: handle.clone(),
        acknowledgement: pinned.acknowledgement.clone(),
        valid_until: next_until,
        lease: layer3_adapter::owner_protocol::SandboxReceiverLease::Standard,
    };
    assert_eq!(
        pinned.renewed_deadline_for_test(&matching, pinned.valid_until, true),
        Some(next_until)
    );
    assert_eq!(
        pinned.renewed_deadline_for_test(&matching, pinned.valid_until, false),
        None
    );
    assert_eq!(pinned.renewed_deadline_for_test(&matching, now, true), None);
    let different_epoch = ConfirmedSandboxReceiver {
        handle: handle.clone(),
        acknowledgement: SandboxOwnerAcknowledgement {
            owner: fixture_owner(2),
        },
        valid_until: next_until,
        lease: layer3_adapter::owner_protocol::SandboxReceiverLease::Standard,
    };
    assert_eq!(
        pinned.renewed_deadline_for_test(&different_epoch, pinned.valid_until, true),
        None
    );
    let different_handle = ConfirmedSandboxReceiver {
        handle: RuntimeHandle::new("other-runtime"),
        acknowledgement: pinned.acknowledgement.clone(),
        valid_until: next_until,
        lease: layer3_adapter::owner_protocol::SandboxReceiverLease::Standard,
    };
    assert_eq!(
        pinned.renewed_deadline_for_test(&different_handle, pinned.valid_until, true),
        None
    );
}

#[tokio::test(start_paused = true)]
async fn provider_verification_and_fresh_send_outlive_the_first_receiver_grant() {
    let started = Instant::now();
    let expiration = started + Duration::from_secs(1);
    let result = run_until(
        started + Duration::from_secs(10),
        while_placed(|| Some(started + Duration::from_secs(10)), async {
            tokio::time::sleep_until(expiration + Duration::from_secs(1)).await;
            let fresh_grant_expiry = Instant::now() + Duration::from_secs(2);
            run_until(fresh_grant_expiry, async {
                tokio::time::sleep(Duration::from_secs(1)).await;
                42_u8
            })
            .await
        }),
    )
    .await;
    assert_eq!(result, Some(Some(Some(42))));
    assert!(Instant::now() > expiration);
}

#[tokio::test(start_paused = true)]
async fn placement_renewal_keeps_the_same_provider_future_pending() {
    let started = Instant::now();
    let deadline = Cell::new(started + Duration::from_secs(2));
    let calls = Cell::new(0);
    let (result, ()) = tokio::join!(
        while_placed(|| Some(deadline.get()), async {
            calls.set(calls.get() + 1);
            tokio::time::sleep_until(started + Duration::from_secs(3)).await;
            Instant::now()
        },),
        async {
            tokio::time::sleep_until(started + Duration::from_secs(1)).await;
            deadline.set(started + Duration::from_secs(5));
        },
    );
    assert_eq!(result, Some(started + Duration::from_secs(3)));
    assert_eq!(calls.get(), 1);
}

fn placement_members(ids: &[&str]) -> Membership {
    Membership {
        now_ms: 0,
        members: ids
            .iter()
            .map(|id| Member {
                instance_id: (*id).into(),
                protocol: PROTOCOL_VERSION,
                relay_address: "http://example.invalid".into(),
                expires_at_ms: 60_000,
                draining: false,
                owned_agents: 0,
                max_owned_agents: 1,
            })
            .collect(),
    }
}

/// Publish `members` as routing generation `generation`, valid for ten seconds.
fn publish_placement(router: &ShardRouter, generation: u64, members: &[&str]) {
    let now = Instant::now();
    let update = MembershipUpdate::Confirmed(ConfirmedMembership {
        sequence: generation,
        routing_generation: generation,
        membership: placement_members(members),
        sample_started_at: now,
        valid_until: now + Duration::from_secs(10),
    });
    router.replace_membership(&update, now).unwrap();
}

/// A Sandbox claimed by member `a` alone, whose shard member `b` takes once
/// both members are placed.
fn claimed_by_a(routing: &DispatchRouting) -> ScopedCandidate<SandboxId> {
    let both = placement_members(&["a", "b"]);
    let id = (0_u32..)
        .map(|n| SandboxId(format!("fixture-sandbox-{n}")))
        .find(|id| {
            preferred_member(id, &both)
                .unwrap()
                .is_some_and(|member| member.instance_id == "b")
        })
        .unwrap();
    let view = routing.snapshot(Instant::now()).unwrap();
    let scope = view.work_scope().unwrap();
    let candidate = ScopedCandidate {
        id: id.clone(),
        shard_id: layer2_core::sandbox_shard_id(id.as_str()),
        sandbox_id: id,
        placement_revision: scope.placement_revision,
    };
    assert!(scope.member_instance_id == "a" && scope.accepts(&candidate));
    candidate
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody() {
    use crate::agent_manager::takeover::{DurableSandboxReceiverCustody, MongoOperationGrant};
    use mongodb::{
        bson::{self, doc, DateTime, Document},
        event::{command::CommandEvent, EventHandler},
        options::ClientOptions,
    };
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    let reads = Arc::new(std::sync::Mutex::new(Vec::new()));
    let observed = reads.clone();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if matches!(event.command_name.as_str(), "find" | "aggregate") {
                observed.lock().unwrap().push(event.command_name);
            }
        }
    }));
    let client = mongodb::Client::with_options(options).unwrap();
    let name = format!("cma_receiver_reads_{}", uuid::Uuid::new_v4().simple());
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let db = client.database(&name);
    let rows = db.collection::<Document>("sandboxes");
    let (router, routing) = DispatchRouting::fixture_router("a");
    publish_placement(&router, 1, &["a"]);
    let candidate = claimed_by_a(&routing);
    let handle = RuntimeHandle::new("fixture-runtime");
    let mut owner = fixture_owner(1);
    owner.instance_id = "a".into();
    owner.runtime.sandbox_id = candidate.id.to_string();
    let claim = OperationContext {
        sandbox_id: candidate.id.clone(),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(
            None,
            "fixture-pause".into(),
            MajorOpKind::PauseSandbox,
            owner.instance_id.clone(),
            DateTime::now().timestamp_millis(),
        )
        .unwrap(),
        owner_epoch: owner.epoch,
        runtime_generation: owner.runtime.generation,
        attempt: 0,
        quiescence_target: QuiescenceTarget::RetainedRuntime {
            runtime_id: handle.0.clone(),
            boot_id: owner.runtime.boot_id.clone(),
            home_identity: owner.runtime.home_identity.clone(),
        },
    };
    let port = Arc::new(ReceiverGatePort::new(handle.clone()));
    let custody = Arc::new(DurableSandboxReceiverCustody::new(
        Arc::new(MongoOperationGrant {
            store: store.clone(),
            routing: routing.clone(),
        }),
        port.clone(),
    ));
    let scope = ReceiverScope {
        routing,
        candidate,
        claim: claim.clone(),
        store,
        custody,
        stopped: None,
        provider_replay: None,
        initial_receiver: Arc::default(),
    };
    reads.lock().unwrap().clear();
    assert!(scope
        .read_matching_operation(&claim)
        .await
        .unwrap()
        .is_none());
    assert_eq!(*reads.lock().unwrap(), ["find"]);
    rows.insert_one(doc! {
        "_id": claim.sandbox_id.as_str(), "status": "pausing",
        "shard_id": i32::from(scope.candidate.shard_id), "owner_epoch": 1_i64,
        "runtime_generation": 1_i64,
        "op_lease": bson::serialize_to_document(&claim.lease).unwrap(),
        "op_quiescence_target": bson::serialize_to_document(&claim.quiescence_target).unwrap(),
    })
    .await
    .unwrap();
    // A scope accepts expiry drift in either direction without accepting a new fence.
    let mut changed = claim.clone();
    changed.lease.lease_until_ms += 1;
    assert!(scope.accepts_claim(&changed));
    changed.lease.lease_until_ms -= 2;
    assert!(scope.accepts_claim(&changed));
    changed.lease.op_fence += 1;
    assert!(!scope.accepts_claim(&changed));

    reads.lock().unwrap().clear();
    let mut foreign = claim.clone();
    foreign.lease.owner_member = "foreign".into();
    assert!(scope
        .read_matching_operation(&foreign)
        .await
        .unwrap()
        .is_none());
    assert!(
        reads.lock().unwrap().is_empty(),
        "foreign member must not read the Store"
    );

    let same = scope
        .read_matching_operation(&claim)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(same, claim);
    assert!(!reads.lock().unwrap().is_empty());

    reads.lock().unwrap().clear();
    let mut longer = claim.clone();
    longer.lease.lease_until_ms += 1;
    assert!(scope
        .read_matching_operation(&longer)
        .await
        .unwrap()
        .is_none());
    assert!(
        !reads.lock().unwrap().is_empty(),
        "the shortened Store observation must be read"
    );

    // Test both directions of epoch drift. The row has no bound incarnation;
    // the fresh binding read must refuse before a custody challenge.
    for original_epoch in [0, 2] {
        let mut stale_scope = scope.clone();
        stale_scope.claim.owner_epoch = original_epoch;
        reads.lock().unwrap().clear();
        assert!(stale_scope
            .confirm_committed_receiver(&claim, &handle, &owner.runtime)
            .await
            .unwrap()
            .is_none());
        assert_eq!(*reads.lock().unwrap(), ["find"]);
    }

    reads.lock().unwrap().clear();
    assert!(scope
        .confirm_committed_receiver(&claim, &handle, &owner.runtime)
        .await
        .unwrap()
        .is_some());
    assert_eq!(
        *reads.lock().unwrap(),
        ["aggregate", "aggregate", "aggregate"],
        "fresh confirmation retains all three observations",
    );

    reads.lock().unwrap().clear();
    let different_handle = RuntimeHandle::new("foreign-runtime");
    assert!(scope
        .confirm_committed_receiver(&claim, &different_handle, &owner.runtime)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        *reads.lock().unwrap(),
        ["aggregate", "aggregate", "aggregate"]
    );

    let pinned = confirm_on_port(&port, &handle, &owner).await;
    reads.lock().unwrap().clear();
    let renewed = scope
        .renew_receiver(&claim, &pinned, pinned.valid_until)
        .await
        .unwrap();
    assert!(renewed > pinned.valid_until);
    assert_eq!(
        *reads.lock().unwrap(),
        ["aggregate", "aggregate"],
        "the pinned renewal observes the exact operation before and after the HTTP exchange",
    );

    rows.update_one(
        doc! {"_id": claim.sandbox_id.as_str()},
        doc! {"$inc": {"owner_epoch": 1_i64}},
    )
    .await
    .unwrap();
    *scope.initial_receiver.lock().unwrap() = Some(pinned);
    assert!(scope
        .take_initial_receiver(&claim, &handle, &owner.runtime)
        .await
        .unwrap()
        .is_none());
    assert!(scope.initial_receiver.lock().unwrap().is_none());
    assert!(scope
        .confirm_committed_receiver(&claim, &handle, &owner.runtime)
        .await
        .unwrap()
        .is_none());
    // Drive the actual authority.run wrapper with its task-local scope.
    use tracing::instrument::WithSubscriber;
    let capture = crate::runtime_request_audit::tests::LogCapture::default();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(capture.clone())
        .finish();
    publish_placement(&router, 2, &["a"]);
    let authority = SandboxDispatchAuthority {
        enter_before: Instant::now(),
        entry_witness: Some("fixture_dispatch_entry"),
        server_clock: None,
        scope: scope.clone(),
    };
    let output = async {
        assert_eq!(
            authority
                .run(async { panic!("expired entry polled") })
                .await,
            None::<u8>
        );
        assert!(!capture.text().contains("fixture_dispatch_entry"));
        let authority = SandboxDispatchAuthority {
            enter_before: Instant::now() + Duration::from_secs(1),
            ..authority
        };
        let samples = Cell::new(0);
        let deadline = authority.enter_before;
        let output = authority
            .run_with_entry_clock(
                || {
                    let index = samples.get();
                    samples.set(index + 1);
                    match index {
                        0 => deadline - Duration::from_nanos(1),
                        1 => deadline,
                        _ => panic!("unexpected entry sample"),
                    }
                },
                async { panic!("effect polled at the second entry deadline") },
            )
            .await;
        assert_eq!(samples.get(), 2);
        assert_eq!(output, None::<u8>);
        assert!(!capture.text().contains("fixture_dispatch_entry"));
        assert!(!capture
            .text()
            .contains("Sandbox operation effect ended with its placement"));
        assert_eq!(
            authority
                .run(async {
                    assert!(
                        capture.text().contains("fixture_dispatch_entry"),
                        "entry witness must precede the effect"
                    );
                    assert!(require_sandbox_provider_placement(&claim).is_ok());
                    Some(7u8)
                })
                .await,
            Some(Some(7))
        );
        assert_eq!(authority.run(async { None::<u8> }).await, Some(None));
        let witnessed = capture.text().matches("fixture_dispatch_entry").count();
        publish_placement(&router, 3, &["a", "b"]);
        assert_eq!(
            authority
                .run(async { panic!("effect polled after placement moved") })
                .await,
            None::<u8>
        );
        let text = capture.text();
        assert_eq!(text.matches("fixture_dispatch_entry").count(), witnessed);
        assert_eq!(
            text.matches("Sandbox operation effect ended with its placement")
                .count(),
            1
        );
    }
    .with_subscriber(subscriber);
    output.await;
    db.drop().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn ready_placement_effect_wins_a_closed_watch_tie() {
    let (publisher, mut revisions) = tokio::sync::watch::channel(1);
    drop(publisher);
    let deadline = Instant::now() + Duration::from_secs(1);
    let output = placement::while_held(&mut revisions, || Some(deadline), async { 7u8 }).await;
    assert_eq!(output, Some(7));
}

#[tokio::test(start_paused = true)]
async fn running_effect_outlives_a_new_revision_that_keeps_its_shard() {
    let (router, routing) = DispatchRouting::fixture_router("a");
    publish_placement(&router, 1, &["a"]);
    let candidate = claimed_by_a(&routing);
    let mut revisions = routing.subscribe_placement_revision();
    let started = Instant::now();
    let publisher = tokio::spawn(async move {
        tokio::time::sleep_until(started + Duration::from_secs(1)).await;
        publish_placement(&router, 2, &["a"]);
    });
    let output = placement::while_held(
        &mut revisions,
        || placement::held_placement(&routing, &candidate, "a"),
        async {
            tokio::time::sleep_until(started + Duration::from_secs(2)).await;
            42_u8
        },
    )
    .await;
    publisher.await.unwrap();
    assert_eq!(output, Some(42));
    assert_eq!(Instant::now(), started + Duration::from_secs(2));
    // The effect observed the new revision while it was parked.
    assert!(!revisions.has_changed().unwrap());
    let view = routing.snapshot(Instant::now()).unwrap();
    assert!(view.placement_revision() > candidate.placement_revision);
}

#[tokio::test(start_paused = true)]
async fn running_effect_stops_when_its_shard_moves_to_another_member() {
    let (router, routing) = DispatchRouting::fixture_router("a");
    publish_placement(&router, 1, &["a"]);
    let candidate = claimed_by_a(&routing);
    let mut revisions = routing.subscribe_placement_revision();
    let started = Instant::now();
    // Publish from another task: only the revision watch wakes the parked effect.
    let publisher = tokio::spawn(async move {
        tokio::time::sleep_until(started + Duration::from_secs(1)).await;
        publish_placement(&router, 2, &["a", "b"]);
    });
    let output = placement::while_held(
        &mut revisions,
        || placement::held_placement(&routing, &candidate, "a"),
        async {
            tokio::time::sleep_until(started + Duration::from_secs(3)).await;
            panic!("provider mutation continued after its shard moved");
        },
    )
    .await;
    publisher.await.unwrap();
    assert_eq!(output, None::<()>);
    assert_eq!(Instant::now(), started + Duration::from_secs(1));
}

#[tokio::test(start_paused = true)]
async fn running_effect_needs_the_lease_member_and_an_unexpired_placement() {
    let (router, routing) = DispatchRouting::fixture_router("a");
    publish_placement(&router, 1, &["a"]);
    let candidate = claimed_by_a(&routing);
    let mut revisions = routing.subscribe_placement_revision();
    let other_member = placement::while_held(
        &mut revisions,
        || placement::held_placement(&routing, &candidate, "b"),
        async { panic!("effect polled for a lease another member holds") },
    )
    .await;
    assert_eq!(other_member, None::<()>);

    let started = Instant::now();
    let expired = placement::while_held(
        &mut revisions,
        || placement::held_placement(&routing, &candidate, "a"),
        async {
            tokio::time::sleep_until(started + Duration::from_secs(20)).await;
            panic!("provider mutation outlived its placement");
        },
    )
    .await;
    assert_eq!(expired, None::<()>);
    assert_eq!(Instant::now(), started + Duration::from_secs(10));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn late_revive_acquisition_refreshes_the_committed_operation_under_its_hard_stop() {
    use crate::agent_manager::takeover::{DurableSandboxReceiverCustody, MongoOperationGrant};
    use mongodb::bson::{self, doc, DateTime, Document};

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let name = format!("cma_late_revive_{}", uuid::Uuid::new_v4().simple());
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let db = client.database(&name);
    let rows = db.collection::<Document>("sandboxes");
    let (router, routing) = DispatchRouting::fixture_router("a");
    publish_placement(&router, 1, &["a"]);
    let candidate = claimed_by_a(&routing);
    let handle = RuntimeHandle::new("fixture-runtime");
    let mut owner = fixture_owner(1);
    owner.instance_id = "a".into();
    owner.runtime.sandbox_id = candidate.id.to_string();
    let mut claim = OperationContext {
        sandbox_id: candidate.id.clone(),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(
            None,
            "fixture-revive".into(),
            MajorOpKind::ReviveSandbox,
            owner.instance_id.clone(),
            DateTime::now().timestamp_millis(),
        )
        .unwrap(),
        owner_epoch: owner.epoch,
        runtime_generation: owner.runtime.generation,
        attempt: 0,
        quiescence_target: QuiescenceTarget::RetainedRuntime {
            runtime_id: handle.0.clone(),
            boot_id: "old-boot".into(),
            home_identity: owner.runtime.home_identity.clone(),
        },
    };
    let custody = Arc::new(DurableSandboxReceiverCustody::new(
        Arc::new(MongoOperationGrant {
            store: store.clone(),
            routing: routing.clone(),
        }),
        Arc::new(ReceiverGatePort::new(handle)),
    ));

    for hard_stop in [false, true] {
        let now = DateTime::now().timestamp_millis();
        claim.lease.lease_until_ms = now + if hard_stop { 900 } else { 1_500 };
        claim.lease.deadline_at_ms = now + if hard_stop { 900 } else { 10_000 };
        let row = doc! {
            "_id": candidate.id.as_str(), "status": "reviving",
            "shard_id": i32::from(candidate.shard_id), "owner_epoch": 1_i64,
            "runtime_generation": 1_i64,
            "op_lease": bson::serialize_to_document(&claim.lease).unwrap(),
            "op_quiescence_target": bson::serialize_to_document(&claim.quiescence_target).unwrap(),
        };
        rows.replace_one(doc! {"_id": candidate.id.as_str()}, row)
            .upsert(true)
            .await
            .unwrap();
        let scope = ReceiverScope {
            routing: routing.clone(),
            candidate: candidate.clone(),
            claim: claim.clone(),
            store: store.clone(),
            custody: custody.clone(),
            stopped: None,
            provider_replay: None,
            initial_receiver: Arc::default(),
        };
        let refreshed = scope.refresh_revive_acquisition(&claim).await.unwrap();
        if hard_stop {
            assert!(refreshed.is_none());
        } else {
            let refreshed = refreshed.expect("the short late claim is extended before challenge");
            assert!(refreshed.lease.lease_until_ms > claim.lease.lease_until_ms);
            assert_eq!(refreshed.lease.deadline_at_ms, claim.lease.deadline_at_ms);
            assert!(acquire::renews_operation(&refreshed, &claim));
        }
    }
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_scope_binds_before_read_and_arms_only_the_exact_confirmation() {
    use layer2_core::agent_ownership::WorkScope;
    use mongodb::{
        bson::{self, doc, DateTime, Document},
        event::{command::CommandEvent, EventHandler},
        options::ClientOptions,
    };
    use std::sync::Mutex;

    #[derive(Clone, Copy, Debug)]
    enum Reply {
        Grant,
        Refuse,
        WrongHandle,
    }

    struct Custody {
        events: Arc<Mutex<Vec<&'static str>>>,
        committed: OperationContext,
        owner: SandboxTransportOwner,
        handle: RuntimeHandle,
        until: Instant,
        reply: Reply,
    }

    #[async_trait::async_trait]
    impl SandboxReceiverCustody for Custody {
        async fn confirm_operation(
            &self,
            scope: &WorkScope<'_>,
            claim: &OperationContext,
        ) -> Result<Option<SandboxOperationAuthority>, SandboxStoreError> {
            assert_eq!(scope.member_instance_id, self.committed.lease.owner_member);
            assert_eq!(claim, &self.committed);
            self.events.lock().unwrap().push("confirm");
            let handle = match self.reply {
                Reply::Grant => self.handle.clone(),
                Reply::Refuse => return Ok(None),
                Reply::WrongHandle => RuntimeHandle::new("other-runtime"),
            };
            Ok(Some(SandboxOperationAuthority::Receiver(
                ConfirmedSandboxReceiver {
                    handle,
                    acknowledgement: SandboxOwnerAcknowledgement {
                        owner: self.owner.clone(),
                    },
                    valid_until: self.until,
                    lease: layer3_adapter::owner_protocol::SandboxReceiverLease::Standard,
                },
            )))
        }

        fn dispatch_confirmed(&self, claim: &OperationContext) {
            assert_eq!(claim, &self.committed);
            self.events.lock().unwrap().push("dispatch");
        }
    }

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    let events = Arc::new(Mutex::new(Vec::new()));
    let mongo_events = events.clone();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            match event.command_name.as_str() {
                "aggregate" => mongo_events.lock().unwrap().push("prepared-read"),
                "find" => mongo_events.lock().unwrap().push("ordinary-read"),
                _ => {}
            }
        }
    }));
    let client = mongodb::Client::with_options(options).unwrap();
    let database = format!("cma_prepared_scope_{}", uuid::Uuid::new_v4().simple());
    let store = Arc::new(MongoSandboxStore::open(&client, &database).await.unwrap());
    let db = client.database(&database);
    let rows = db.collection::<Document>("sandboxes");
    let (router, routing) = DispatchRouting::fixture_router("a");
    publish_placement(&router, 1, &["a"]);
    let candidate = claimed_by_a(&routing);
    let handle = RuntimeHandle::new("fixture-runtime");
    let mut owner = fixture_owner(1);
    owner.instance_id = "a".into();
    owner.runtime.sandbox_id = candidate.id.to_string();
    for (index, (reply, withdraw)) in [
        (Reply::Grant, false),
        (Reply::Refuse, false),
        (Reply::WrongHandle, false),
        (Reply::Grant, true),
    ]
    .into_iter()
    .enumerate()
    {
        let now_ms = DateTime::now().timestamp_millis();
        let claim = OperationContext {
            sandbox_id: candidate.id.clone(),
            resource: OperationResource::Sandbox,
            lease: ActiveOpLease::successor(
                None,
                "fixture-revive".into(),
                MajorOpKind::ReviveSandbox,
                owner.instance_id.clone(),
                now_ms,
            )
            .unwrap(),
            owner_epoch: owner.epoch,
            runtime_generation: owner.runtime.generation,
            attempt: 0,
            quiescence_target: QuiescenceTarget::RetainedRuntime {
                runtime_id: handle.0.clone(),
                boot_id: "old-boot".into(),
                home_identity: owner.runtime.home_identity.clone(),
            },
        };
        let mut committed = claim.clone();
        committed.lease.lease_until_ms += 200;
        rows.replace_one(doc! {"_id": candidate.id.as_str()}, doc! {
            "_id": candidate.id.as_str(), "status": "reviving",
            "shard_id": i32::from(candidate.shard_id), "owner_epoch": 1_i64,
            "runtime_generation": 1_i64,
            "op_lease": bson::serialize_to_document(&committed.lease).unwrap(),
            "op_quiescence_target": bson::serialize_to_document(&committed.quiescence_target).unwrap(),
        })
        .upsert(true)
        .await
        .unwrap();

        let generation = 2 + 2 * index as u64;
        publish_placement(&router, generation, &["a"]);
        let until = Instant::now() + Duration::from_secs(1);
        let initial_receiver = Arc::new(Mutex::new(Some(ConfirmedSandboxReceiver {
            handle: handle.clone(),
            acknowledgement: SandboxOwnerAcknowledgement {
                owner: owner.clone(),
            },
            valid_until: until,
            lease: layer3_adapter::owner_protocol::SandboxReceiverLease::Standard,
        })));
        let scope = ReceiverScope {
            routing: routing.clone(),
            candidate: candidate.clone(),
            claim: claim.clone(),
            store: store.clone(),
            custody: Arc::new(Custody {
                events: events.clone(),
                committed: committed.clone(),
                owner: owner.clone(),
                handle: handle.clone(),
                until,
                reply,
            }),
            stopped: None,
            provider_replay: None,
            initial_receiver: initial_receiver.clone(),
        };
        let is_prepared = || {
            events.lock().unwrap().push("prepared-mode");
            true
        };
        let bind_placement = |check: ReceiverPlacementCheck| {
            events.lock().unwrap().push("bind");
            assert!(check());
            if withdraw {
                publish_placement(&router, generation + 1, &["b"]);
                assert!(!check());
            }
        };
        let arm_send = |received: Instant| {
            assert_eq!(received, until);
            events.lock().unwrap().push("arm");
        };
        let hooks = PreparedReceiverHooks {
            is_prepared: &is_prepared,
            bind_placement: &bind_placement,
            arm_send: &arm_send,
        };
        events.lock().unwrap().clear();
        let result = with_receiver_hooks(
            &claim,
            &handle,
            &owner.runtime,
            async {
                panic!("provider polled without a scope");
            },
            &hooks,
        )
        .await
        .unwrap();
        assert_eq!(result, None::<u8>);
        assert!(events.lock().unwrap().is_empty());

        let result = RECEIVER_SCOPE
            .scope(
                scope,
                with_receiver_hooks(
                    &claim,
                    &handle,
                    &owner.runtime,
                    async {
                        events.lock().unwrap().push("effect");
                        17u8
                    },
                    &hooks,
                ),
            )
            .await
            .unwrap();
        let cached = initial_receiver.lock().unwrap();
        let cached = cached
            .as_ref()
            .expect("prepared acquisition must preserve the initial cache");
        assert_eq!(cached.handle, handle);
        assert_eq!(cached.acknowledgement.owner, owner);
        assert_eq!(cached.valid_until, until);
        let mut expected = vec!["prepared-mode", "bind", "prepared-mode"];
        if !withdraw {
            expected.extend(["prepared-read", "confirm"]);
        }
        if matches!(reply, Reply::Grant) && !withdraw {
            expected.extend(["arm", "dispatch", "effect"]);
            assert_eq!(result, Some(17));
        } else {
            assert_eq!(result, None);
        }
        assert_eq!(
            *events.lock().unwrap(),
            expected,
            "{reply:?} withdraw={withdraw}"
        );
    }
    db.drop().await.unwrap();
}

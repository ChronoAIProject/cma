use super::*;
use crate::agent_manager::shard_router::{preferred_member, ShardRouter};
use crate::agent_manager::takeover::receiver_gate_port::{GateEvent, ReceiverGatePort};
use crate::agent_manager::takeover::{RenewedDeadlineForTest, SandboxEpochReceiver};
use crate::sandbox::worker::fenced_timeout::OperationResource;
use layer2_core::agent_ownership::{
    test_support::MemoryOwnershipStore, ConfirmedMembership, Member, Membership, MembershipUpdate,
    OwnershipCoordinator, PROTOCOL_VERSION,
};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer3_adapter::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxOwnerConfirmation, SandboxTransportOwner,
    OWNER_PROTOCOL_VERSION, SANDBOX_RECEIVER_LEASE_MS,
};
use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

#[tokio::test(start_paused = true)]
async fn receiver_clock_uses_whole_elapsed_milliseconds_and_keeps_both_signed_bounds() {
    use super::acquire::advance_server_time_ms;
    use cma_operation_runner::receiver::advance_receiver_server_time;

    let sampled = Instant::now();
    tokio::time::advance(Duration::from_micros(1_999)).await;
    assert_eq!(advance_server_time_ms(-5, sampled), -4);
    tokio::time::advance(Duration::from_micros(1)).await;
    assert_eq!(advance_server_time_ms(-5, sampled), -3);
    assert_eq!(advance_receiver_server_time(i64::MAX - 1, 5), i64::MAX);
    assert_eq!(advance_receiver_server_time(i64::MIN, u128::MAX), -1);
    assert_eq!(advance_receiver_server_time(i64::MIN, 0), i64::MIN);
}

#[test]
fn displaced_claim_wakes_the_retained_assignment_before_considering_release() {
    use cma_operation_runner::receiver::{displaced_claim_action, DisplacedClaimAction};
    use layer2_core::agent_ownership::WorkScope;
    use layer2_core::sandbox::lifecycle::SandboxStatus;

    let scope = || WorkScope {
        member_instance_id: "lease-member",
        protocol: PROTOCOL_VERSION,
        buckets: &[7, 9],
        placement_revision: 20,
    };
    assert_eq!(
        displaced_claim_action(Some(&scope()), "lease-member", 7, MajorOpKind::Turn),
        DisplacedClaimAction::Wake,
    );
    for (placement, member, shard) in [
        (Some(scope()), "different-member", 7),
        (Some(scope()), "lease-member", 8),
        (None, "lease-member", 7),
    ] {
        assert_eq!(
            displaced_claim_action(
                placement.as_ref(),
                member,
                shard,
                MajorOpKind::ReviveSandbox
            ),
            DisplacedClaimAction::ReleaseThenWake(SandboxStatus::Reviving),
        );
    }
    assert_eq!(
        displaced_claim_action(None, "lease-member", 7, MajorOpKind::Turn),
        DisplacedClaimAction::Ignore,
    );
}

#[test]
fn sandbox_worker_uses_only_the_persisted_status_of_each_sandbox_operation() {
    use layer2_core::sandbox::lifecycle::SandboxStatus;

    for (kind, status) in [
        (
            MajorOpKind::ClaimPreparedSandbox,
            SandboxStatus::Provisioning,
        ),
        (MajorOpKind::ProvisionSandbox, SandboxStatus::Provisioning),
        (MajorOpKind::PauseSandbox, SandboxStatus::Pausing),
        (MajorOpKind::ReviveSandbox, SandboxStatus::Reviving),
        (MajorOpKind::UpdateSandboxImage, SandboxStatus::Rotating),
        (MajorOpKind::RetireSandbox, SandboxStatus::Retiring),
    ] {
        assert_eq!(persisted_sandbox_status(kind).unwrap(), status);
    }
    for kind in [
        MajorOpKind::CreateWorkspace,
        MajorOpKind::RemoveWorkspace,
        MajorOpKind::StartAgent,
        MajorOpKind::Turn,
        MajorOpKind::StopAgent,
        MajorOpKind::RestartAgent,
        MajorOpKind::DeleteAgent,
    ] {
        assert_eq!(
            persisted_sandbox_status(kind).unwrap_err(),
            SandboxStoreError::InvalidTransaction("Sandbox worker received a child operation"),
        );
    }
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
    for (expires, placed, send_handle, expected_placement_reads) in [
        (now, true, &handle, 1),
        (now + Duration::from_secs(1), false, &handle, 1),
        (now + Duration::from_secs(1), true, &other_handle, 0),
    ] {
        let placement_reads = Cell::new(0);
        let receiver = ConfirmedSandboxReceiver {
            handle: handle.clone(),
            acknowledgement: SandboxOwnerAcknowledgement {
                owner: fixture_owner(1),
            },
            valid_until: expires,
            lease: layer3_adapter::owner_protocol::SandboxReceiverLease::Standard,
        };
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
        assert_eq!(placement_reads.get(), expected_placement_reads);
    }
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
    let unchanged_deadline = ConfirmedSandboxReceiver {
        handle: handle.clone(),
        acknowledgement: pinned.acknowledgement.clone(),
        valid_until: pinned.valid_until,
        lease: pinned.lease,
    };
    assert_eq!(
        pinned.renewed_deadline_for_test(&unchanged_deadline, pinned.valid_until, true),
        Some(pinned.valid_until)
    );
    let expired_new = ConfirmedSandboxReceiver {
        handle: handle.clone(),
        acknowledgement: pinned.acknowledgement.clone(),
        valid_until: now,
        lease: pinned.lease,
    };
    assert_eq!(
        pinned.renewed_deadline_for_test(&expired_new, pinned.valid_until, true),
        None
    );
    let mut changed_generation = pinned.acknowledgement.clone();
    changed_generation.owner.runtime.generation += 1;
    let renewed_generation = ConfirmedSandboxReceiver {
        handle: handle.clone(),
        acknowledgement: changed_generation,
        valid_until: next_until,
        lease: pinned.lease,
    };
    assert_eq!(
        pinned.renewed_deadline_for_test(&renewed_generation, pinned.valid_until, true),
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
    let (router, routing) = DispatchRouting::standalone("a".into());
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
    rows.insert_one(doc! {
        "_id": candidate.id.as_str(), "status": "pausing",
        "shard_id": i32::from(candidate.shard_id), "owner_epoch": 1_i64,
        "runtime_generation": 1_i64,
        "op_lease": bson::serialize_to_document(&claim.lease).unwrap(),
        "op_quiescence_target": bson::serialize_to_document(&claim.quiescence_target).unwrap(),
    })
    .await
    .unwrap();
    let port = Arc::new(ReceiverGatePort::new(handle.clone()));
    let pinned = confirm_on_port(&port, &handle, &owner).await;
    let custody = Arc::new(DurableSandboxReceiverCustody::new(
        Arc::new(MongoOperationGrant {
            store: store.clone(),
            routing: routing.clone(),
        }),
        port,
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
    let mut refreshed = claim.clone();
    refreshed.lease.lease_until_ms += 1;
    assert!(scope.accepts_claim(&refreshed));
    refreshed.owner_epoch += 1;
    assert!(!scope.accepts_claim(&refreshed));

    let mut stale = claim.clone();
    stale.owner_epoch -= 1;
    let mut different_attempt = claim.clone();
    different_attempt.attempt += 1;
    for rejected in [&stale, &different_attempt] {
        assert!(!scope.accepts_claim(rejected));
        assert!(scope
            .confirm_receiver(rejected, &handle, &owner.runtime)
            .await
            .unwrap()
            .is_none());
    }
    assert!(reads.lock().unwrap().is_empty());

    assert!(scope
        .renew_receiver(&claim, &pinned, Instant::now())
        .await
        .is_none());
    assert!(reads.lock().unwrap().is_empty());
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

    *scope.initial_receiver.lock().unwrap() = Some(pinned);
    let wrong_handle = RuntimeHandle::new("fixture-other-runtime");
    assert!(scope
        .take_initial_receiver(&claim, &wrong_handle, &owner.runtime)
        .await
        .unwrap()
        .is_none());
    let pinned = scope.initial_receiver.lock().unwrap().take().unwrap();
    assert_eq!(
        *reads.lock().unwrap(),
        ["aggregate", "aggregate", "aggregate"]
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
    // A new owner epoch must prove the exact binding before any challenge.
    let mut successor = claim.clone();
    successor.owner_epoch += 1;
    reads.lock().unwrap().clear();
    assert!(scope
        .confirm_committed_receiver(&successor, &handle, &owner.runtime)
        .await
        .unwrap()
        .is_none());
    assert_eq!(*reads.lock().unwrap(), ["find"]);

    reads.lock().unwrap().clear();
    assert!(scope
        .confirm_receiver(&successor, &handle, &owner.runtime)
        .await
        .unwrap()
        .is_none());
    assert_eq!(*reads.lock().unwrap(), ["find", "find"]);
    db.drop().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn running_effect_outlives_a_new_revision_that_keeps_its_shard() {
    let (router, routing) = DispatchRouting::standalone("a".into());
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
    // Only a coordinator confirms two members, so this effect runs behind a real one.
    let member = |id| placement_members(&[id]).members.remove(0);
    let store = Arc::new(MemoryOwnershipStore::default());
    let owner = OwnershipCoordinator::register(store.clone(), member("a"))
        .await
        .unwrap();
    let router = Arc::new(ShardRouter::new("a".into()));
    let routing = DispatchRouting::new(owner.clone(), router.clone());
    router
        .replace_membership(&owner.subscribe_membership().borrow(), Instant::now())
        .unwrap();
    let candidate = claimed_by_a(&routing);
    let mut revisions = routing.subscribe_placement_revision();
    let started = Instant::now();
    // Publish from another task: only the revision watch wakes the parked effect.
    let publisher = tokio::spawn(async move {
        tokio::time::sleep_until(started + Duration::from_secs(1)).await;
        let peer = OwnershipCoordinator::register(store, member("b"))
            .await
            .unwrap();
        owner.maintain().await.unwrap();
        router
            .replace_membership(&owner.subscribe_membership().borrow(), Instant::now())
            .unwrap();
        peer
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
    let _peer = publisher.await.unwrap();
    assert_eq!(output, None::<()>);
    assert_eq!(Instant::now(), started + Duration::from_secs(1));
    let view = routing.snapshot(Instant::now()).unwrap();
    let holder = view.owner_of(candidate.shard_id).unwrap();
    assert_eq!(holder.instance_id, "b");
}

#[tokio::test(start_paused = true)]
async fn running_effect_needs_the_lease_member_and_an_unexpired_placement() {
    let (router, routing) = DispatchRouting::standalone("a".into());
    publish_placement(&router, 1, &["a"]);
    let candidate = claimed_by_a(&routing);
    let mut revisions = routing.subscribe_placement_revision();
    let mut wrong_shard = candidate.clone();
    wrong_shard.shard_id ^= 1;
    assert!(placement::held_placement(&routing, &wrong_shard, "a").is_none());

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

#[test]
fn scheduled_operation_readback_accepts_only_lease_extension() {
    let pinned = OperationContext {
        sandbox_id: SandboxId("fixture-scheduled-receiver".into()),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(
            None,
            "fixture-operation".into(),
            MajorOpKind::ReviveSandbox,
            "fixture-member".into(),
            1_000,
        )
        .unwrap(),
        owner_epoch: 2,
        runtime_generation: 3,
        attempt: 4,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "fixture-allocation".into(),
            claim: None,
            controller: None,
        },
    };
    let mut renewed = pinned.clone();
    renewed.lease = pinned.lease.renew(2_000).unwrap();
    assert!(pinned.renews_receiver_operation(&pinned));
    assert!(renewed.renews_receiver_operation(&pinned));
    assert!(!pinned.renews_receiver_operation(&renewed));

    let mut different_attempt = renewed.clone();
    different_attempt.attempt += 1;
    assert!(!different_attempt.renews_receiver_operation(&pinned));

    let mut different_target = renewed;
    let QuiescenceTarget::Allocation { allocation_id, .. } =
        &mut different_target.quiescence_target
    else {
        panic!("expected allocation target");
    };
    *allocation_id = "other-allocation".into();
    assert!(!different_target.renews_receiver_operation(&pinned));
}

#[tokio::test(start_paused = true)]
async fn worker_authority_requires_a_well_formed_token_even_without_a_retained_binding() {
    let owner = fixture_owner(2);
    let mut claim = OperationContext {
        sandbox_id: SandboxId(owner.runtime.sandbox_id.clone()),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(
            None,
            "fixture-revive".into(),
            MajorOpKind::ReviveSandbox,
            owner.instance_id.clone(),
            1_000,
        )
        .unwrap(),
        owner_epoch: owner.epoch,
        runtime_generation: owner.runtime.generation,
        attempt: 0,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "fixture-allocation".into(),
            claim: None,
            controller: None,
        },
    };
    let mut check = |token: SandboxTransportOwner, expected| {
        assert_eq!(token.validate().is_ok(), expected, "{token:?}");
        claim.lease.owner_member.clone_from(&token.instance_id);
        claim.owner_epoch = token.epoch;
        claim.sandbox_id.0.clone_from(&token.runtime.sandbox_id);
        let authority = SandboxOperationAuthority::Receiver(ConfirmedSandboxReceiver {
            handle: RuntimeHandle::new("fixture-runtime"),
            acknowledgement: SandboxOwnerAcknowledgement { owner: token },
            valid_until: Instant::now() + Duration::from_secs(1),
            lease: layer3_adapter::owner_protocol::SandboxReceiverLease::Standard,
        });
        assert_eq!(authorizes_operation(&claim, &authority), expected);
    };

    check(owner.clone(), true);
    let mut token = owner.clone();
    token.protocol += 1;
    check(token, false);
    let mut token = owner.clone();
    token.epoch = 0;
    check(token, false);
    let mut token = owner.clone();
    token.runtime.generation = 0;
    check(token, false);
    let mut token = owner.clone();
    token.runtime.home_identity = "a".repeat(42);
    check(token, false);
    let mut token = owner.clone();
    token.runtime.home_identity.replace_range(..1, "+");
    check(token, false);
    let mut token = owner.clone();
    token.runtime.home_identity.replace_range(..2, "-_");
    token.instance_id = " é ".into();
    token.runtime.boot_id = "é".repeat(64);
    token.runtime.sandbox_id = "é".repeat(128);
    check(token.clone(), true);
    token.runtime.boot_id.push('a');
    check(token, false);
    let mut token = owner.clone();
    token.instance_id = "\u{2003}".into();
    check(token, false);
    let mut token = owner.clone();
    token.runtime.boot_id.push('\u{009f}');
    check(token, false);
    let mut token = owner;
    token.runtime.sandbox_id = "s".repeat(257);
    check(token, false);
}

#[tokio::test(start_paused = true)]
async fn worker_authority_requires_the_exact_pause_receiver_or_unbound_create() {
    let owner = fixture_owner(2);
    let now = Instant::now();
    let mut claim = OperationContext {
        sandbox_id: SandboxId(owner.runtime.sandbox_id.clone()),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(
            None,
            "fixture-operation".into(),
            MajorOpKind::PauseSandbox,
            owner.instance_id.clone(),
            1_000,
        )
        .unwrap(),
        owner_epoch: owner.epoch,
        runtime_generation: owner.runtime.generation,
        attempt: 0,
        quiescence_target: QuiescenceTarget::RetainedRuntime {
            runtime_id: "fixture-runtime".into(),
            boot_id: owner.runtime.boot_id.clone(),
            home_identity: owner.runtime.home_identity.clone(),
        },
    };
    let granted = |owner: SandboxTransportOwner, valid_until| {
        SandboxOperationAuthority::Receiver(ConfirmedSandboxReceiver {
            handle: RuntimeHandle::new("fixture-runtime"),
            acknowledgement: SandboxOwnerAcknowledgement { owner },
            valid_until,
            lease: layer3_adapter::owner_protocol::SandboxReceiverLease::Standard,
        })
    };
    let until = now + Duration::from_secs(1);
    assert!(authorizes_operation(&claim, &granted(owner.clone(), until)));
    assert!(!authorizes_operation(&claim, &granted(owner.clone(), now)));

    let mut other = owner.clone();
    other.runtime.generation += 1;
    assert!(!authorizes_operation(
        &claim,
        &granted(other.clone(), until)
    ));
    claim.lease.op_kind = MajorOpKind::ReviveSandbox;
    assert!(authorizes_operation(&claim, &granted(other, until)));
    let mut malformed = owner;
    malformed.protocol = 0;
    assert!(!authorizes_operation(&claim, &granted(malformed, until)));

    let cold = SandboxOperationAuthority::UndispatchedCreate { valid_until: until };
    claim.lease.op_kind = MajorOpKind::ProvisionSandbox;
    assert!(!authorizes_operation(&claim, &cold));
    claim.quiescence_target = QuiescenceTarget::Allocation {
        allocation_id: "fixture-allocation".into(),
        claim: None,
        controller: None,
    };
    assert!(authorizes_operation(&claim, &cold));
    claim.lease.op_kind = MajorOpKind::ClaimPreparedSandbox;
    assert!(!authorizes_operation(&claim, &cold));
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
    let (router, routing) = DispatchRouting::standalone("a".into());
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

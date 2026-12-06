use super::*;
use crate::agent_manager::takeover::receiver_gate_port::{GateEvent, ReceiverGatePort};
use crate::agent_manager::takeover::SandboxEpochReceiver;
use crate::sandbox::worker::fenced_timeout::OperationResource;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer3_adapter::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxOwnerConfirmation, SandboxTransportOwner,
    OWNER_PROTOCOL_VERSION, SANDBOX_RECEIVER_LEASE_MS,
};
use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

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
    let challenge = port.challenge(handle, owner).await.unwrap();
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
        };
        let output = send_while_authorized(
            &receiver,
            send_handle,
            || placed,
            || panic!("refused receiver emitted an acceptance witness"),
            async { panic!("refused receiver polled its effect") },
            |_| async { panic!("refused receiver started a renewal") },
        )
        .await;
        assert_eq!(output, None::<()>);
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
            validate_renewed_receiver(receiver_ref, &renewed, previous, true)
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
            validate_renewed_receiver(receiver_ref, &renewed, previous, true)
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
    };
    let next_until = now + Duration::from_millis(SANDBOX_RECEIVER_LEASE_MS + 333);
    let matching = ConfirmedSandboxReceiver {
        handle: handle.clone(),
        acknowledgement: pinned.acknowledgement.clone(),
        valid_until: next_until,
    };
    assert_eq!(
        validate_renewed_receiver(&pinned, &matching, pinned.valid_until, true),
        Some(next_until)
    );
    assert_eq!(
        validate_renewed_receiver(&pinned, &matching, pinned.valid_until, false),
        None
    );
    assert_eq!(
        validate_renewed_receiver(&pinned, &matching, now, true),
        None
    );
    let different_epoch = ConfirmedSandboxReceiver {
        handle: handle.clone(),
        acknowledgement: SandboxOwnerAcknowledgement {
            owner: fixture_owner(2),
        },
        valid_until: next_until,
    };
    assert_eq!(
        validate_renewed_receiver(&pinned, &different_epoch, pinned.valid_until, true),
        None
    );
    let different_handle = ConfirmedSandboxReceiver {
        handle: RuntimeHandle::new("other-runtime"),
        acknowledgement: pinned.acknowledgement.clone(),
        valid_until: next_until,
    };
    assert_eq!(
        validate_renewed_receiver(&pinned, &different_handle, pinned.valid_until, true),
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

#[tokio::test(start_paused = true)]
async fn provider_future_stops_at_expiry_or_a_changed_placement_revision() {
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};

    for renew_with_new_revision in [false, true] {
        let id = SandboxId("fixture-sandbox".into());
        let shard = layer2_core::sandbox_shard_id(id.as_str());
        let candidate = ScopedCandidate {
            id: id.clone(),
            sandbox_id: id,
            shard_id: shard,
            placement_revision: 1,
        };
        let started = Instant::now();
        let revision_changes_at = started + Duration::from_secs(1);
        let initial = started + Duration::from_secs(2);
        let placement = Cell::new((1, initial));
        let (result, ()) = tokio::join!(
            while_placed(
                || {
                    let (placement_revision, deadline) = placement.get();
                    let buckets = [shard];
                    let scope = WorkScope {
                        member_instance_id: "fixture-member",
                        protocol: PROTOCOL_VERSION,
                        buckets: &buckets,
                        placement_revision,
                    };
                    scope.accepts(&candidate).then_some(deadline)
                },
                async {
                    tokio::time::sleep_until(started + Duration::from_secs(3)).await;
                    panic!("provider mutation proceeded without its original placement");
                },
            ),
            async {
                if renew_with_new_revision {
                    tokio::time::sleep_until(revision_changes_at).await;
                    placement.set((2, started + Duration::from_secs(5)));
                }
            },
        );
        assert_eq!(result, None::<()>);
        if renew_with_new_revision {
            assert!((revision_changes_at..=initial).contains(&Instant::now()));
        } else {
            assert_eq!(Instant::now(), initial);
        }
    }
}

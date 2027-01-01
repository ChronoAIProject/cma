use super::*;
use crate::hosted::live::with_pinned_sandbox_owner_renewal;
use crate::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxOwnerConfirmation, SandboxTransportOwner,
    OWNER_PROTOCOL_VERSION,
};

fn owner() -> SandboxTransportOwner {
    SandboxTransportOwner {
        protocol: OWNER_PROTOCOL_VERSION,
        runtime: crate::wire::v4::RuntimeIdentity {
            sandbox_id: "sandbox-one".into(),
            generation: 1,
            home_identity: "a".repeat(43),
            boot_id: "boot-one".into(),
        },
        instance_id: "member-one".into(),
        epoch: 7,
    }
}

async fn exchange(
    fixture: &Fixture,
    owner: &SandboxTransportOwner,
) -> crate::Result<SandboxOwnerAcknowledgement> {
    timed_exchange(fixture, owner).await.map(|(ack, _, _)| ack)
}

async fn timed_exchange(
    fixture: &Fixture,
    owner: &SandboxTransportOwner,
) -> crate::Result<(SandboxOwnerAcknowledgement, Duration, Duration)> {
    let started = tokio::time::Instant::now();
    let challenge = fixture
        .transport
        .challenge_sandbox_owner(&handle(), owner, false)
        .await?;
    let challenged = tokio::time::Instant::now();
    crate::hosted::live::bind_prepared_revive_placement(|| true);
    crate::hosted::live::arm_prepared_revive_confirm(started + Duration::from_secs(1));
    let ack = fixture
        .transport
        .confirm_sandbox_owner(
            &handle(),
            &SandboxOwnerConfirmation {
                owner: owner.clone(),
                nonce: challenge.nonce,
            },
        )
        .await?;
    Ok((ack, challenged - started, challenged.elapsed()))
}

#[tokio::test]
async fn renewal_stays_on_the_pinned_native_receiver() {
    let fixture = fixture().await;
    let owner = owner();
    let acknowledgement = exchange(&fixture, &owner).await.unwrap();
    fixture
        .state
        .pod_binding_delay_ms
        .store(80, Ordering::SeqCst);
    fixture
        .state
        .sandbox_owner_delay_ms
        .store(80, Ordering::SeqCst);

    let before = fixture.state.pod_reads.load(Ordering::SeqCst);
    let started = tokio::time::Instant::now();
    let (baseline, challenge, confirm) = timed_exchange(&fixture, &owner).await.unwrap();
    let old_elapsed = started.elapsed();
    assert_eq!(baseline, acknowledgement);
    assert_eq!(fixture.state.pod_reads.load(Ordering::SeqCst) - before, 2);
    assert!(old_elapsed >= Duration::from_millis(320), "{old_elapsed:?}");
    println!(
        "ordinary ownership exchange elapsed={old_elapsed:?} challenge={challenge:?} confirm={confirm:?} pod_binding_reads=2 runtime_posts=2"
    );

    fixture.state.hold_response.store(true, Ordering::SeqCst);
    let control = tokio::spawn({
        let transport = fixture.transport.clone();
        let acknowledgement = acknowledgement.clone();
        async move {
            crate::hosted::live::with_acknowledged_sandbox_owner(
                &handle(),
                &acknowledgement,
                transport.exchange(&handle(), RequestFrame::Resources),
            )
            .await
        }
    });
    wait_for_request(&fixture, "POST /runtime/control ").await;
    let streams = fixture.state.opened.load(Ordering::SeqCst);
    // Release the effect reply during the second renewal's final proof.
    for number in 1..=2 {
        let before = fixture.state.pod_reads.load(Ordering::SeqCst);
        let started = tokio::time::Instant::now();
        let (renewed, challenge, confirm) = with_pinned_sandbox_owner_renewal(
            &handle(),
            &acknowledgement,
            async {
                let exchange = timed_exchange(&fixture, &owner).await?;
                if number == 2 {
                    fixture.state.hold_response.store(false, Ordering::SeqCst);
                }
                // Represent a durable majority read after the ACK. Its delay
                // must overlap the fresh post-ACK Kubernetes Pod binding.
                tokio::time::sleep(Duration::from_millis(65)).await;
                Ok(exchange)
            },
            std::convert::identity,
        )
        .await
        .unwrap();
        let elapsed = started.elapsed();
        assert_eq!(renewed, acknowledgement);
        assert_eq!(fixture.state.pod_reads.load(Ordering::SeqCst) - before, 2);
        assert_eq!(fixture.state.opened.load(Ordering::SeqCst), streams);
        if number == 1 {
            assert!(!control.is_finished());
        }
        assert!(elapsed >= Duration::from_millis(240), "{elapsed:?}");
        assert!(elapsed <= Duration::from_millis(300), "{elapsed:?}");
        let postproofs = elapsed.saturating_sub(challenge + confirm);
        println!("pinned ownership renewal {number} elapsed={elapsed:?} challenge={challenge:?} confirm={confirm:?} postproofs={postproofs:?} pod_binding_reads=2 runtime_posts=2 new_streams=0 held_effect=true");
    }
    control.await.unwrap().unwrap();
    fixture.transport.retire(&handle()).await.unwrap();
    fixture.drained().await;
}

#[tokio::test]
async fn pinned_startup_receiver_opt_in_is_only_on_the_challenge() {
    let fixture = fixture().await;
    let owner = owner();
    let acknowledgement = exchange(&fixture, &owner).await.unwrap();
    let runtime = handle();
    let opened = fixture.state.opened.load(Ordering::SeqCst);
    let before = fixture.state.requests.lock().unwrap().len();
    let renewed = with_pinned_sandbox_owner_renewal(
        &runtime,
        &acknowledgement,
        async {
            let challenge = fixture
                .transport
                .challenge_sandbox_owner(&runtime, &owner, true)
                .await?;
            assert_eq!(challenge.valid_for_ms, 3_000);
            fixture
                .transport
                .confirm_sandbox_owner(
                    &runtime,
                    &SandboxOwnerConfirmation {
                        owner: owner.clone(),
                        nonce: challenge.nonce,
                    },
                )
                .await
        },
        std::convert::identity,
    )
    .await
    .unwrap();
    assert_eq!(renewed, acknowledgement);
    assert_eq!(fixture.state.opened.load(Ordering::SeqCst), opened);
    {
        let requests = fixture.state.requests.lock().unwrap();
        let observed = &requests[before..];
        assert_eq!(observed.len(), 2);
        assert!(observed[0].starts_with("POST /runtime/manager-ownership/challenge "));
        assert!(observed[0].to_ascii_lowercase().contains("x-cma-sandbox-startup-receiver: 1"));
        assert!(observed[1].starts_with("POST /runtime/manager-ownership/confirm "));
        assert!(!observed[1].to_ascii_lowercase().contains("x-cma-sandbox-startup-receiver: 1"));
    }
    fixture.transport.retire(&runtime).await.unwrap();
    fixture.drained().await;
}

#[tokio::test]
async fn renewal_rejects_replacement_after_confirmation() {
    let fixture = fixture().await;
    let owner = owner();
    let acknowledgement = exchange(&fixture, &owner).await.unwrap();
    let runtime = handle();
    let renew = with_pinned_sandbox_owner_renewal(
        &runtime,
        &acknowledgement,
        async {
            let challenge = fixture
                .transport
                .challenge_sandbox_owner(&runtime, &owner, false)
                .await?;
            fixture
                .state
                .hold_next_pod_reply
                .store(true, Ordering::SeqCst);
            fixture
                .transport
                .confirm_sandbox_owner(
                    &runtime,
                    &SandboxOwnerConfirmation {
                        owner: owner.clone(),
                        nonce: challenge.nonce,
                    },
                )
                .await
        },
        std::convert::identity,
    );
    let replace_in_post_ack_proof = async {
        fixture.state.pod_reply_entered.notified().await;
        fixture.state.replaced.store(true, Ordering::SeqCst);
        fixture.state.pod_reply_release.notify_one();
    };
    let (result, ()) = tokio::time::timeout(Duration::from_secs(2), async {
        tokio::join!(renew, replace_in_post_ack_proof)
    })
    .await
    .expect("fresh Pod proof after ACK");
    assert!(
        matches!(result, Err(AdapterError::AccessRevoked)),
        "{result:?}"
    );
    assert_eq!(fixture.state.opened.load(Ordering::SeqCst), 1);
    fixture.drained().await;
}

#[tokio::test]
async fn late_renewal_proof_keeps_the_successor_slot() {
    use native_pool::NativeHttpLane::Ownership;

    let fixture = fixture().await;
    let old_endpoint = fixture.endpoint().await;
    let old = fixture
        .transport
        .native_slot_for(&old_endpoint, Ownership)
        .await
        .unwrap();
    fixture
        .state
        .hold_next_pod_reply
        .store(true, Ordering::SeqCst);
    let delayed = fixture.transport.prove_renewal_pod(&old_endpoint, &old);
    let install_successor = async {
        fixture.state.pod_reply_entered.notified().await;
        fixture.state.replaced.store(true, Ordering::SeqCst);
        let RuntimeDiscovery::AgentSandbox(client) = &fixture.transport.client else {
            unreachable!()
        };
        let handle = handle();
        let binding = client.pod_binding(&handle).await.unwrap();
        let endpoint = old_endpoint.clone().with_native_binding(handle, binding);
        let successor = fixture
            .transport
            .native_slot_for(&endpoint, Ownership)
            .await
            .unwrap();
        fixture.state.pod_reply_release.notify_one();
        successor
    };
    let (result, successor) = tokio::time::timeout(Duration::from_secs(2), async {
        tokio::join!(delayed, install_successor)
    })
    .await
    .unwrap();
    assert!(
        matches!(result, Err(AdapterError::AccessRevoked)),
        "{result:?}"
    );
    assert!(*old.cancellation().borrow());
    assert!(!*successor.cancellation().borrow());
    let present = fixture
        .transport
        .state
        .lock()
        .await
        .native_http
        .get(&(handle(), Ownership))
        .cloned()
        .unwrap();
    assert!(Arc::ptr_eq(&present, &successor));
    fixture.transport.retire(&handle()).await.unwrap();
    fixture.drained().await;
}

#[tokio::test]
async fn renewal_only_confirms_the_issued_nonce_once() {
    let fixture = fixture().await;
    let owner = owner();
    let acknowledgement = exchange(&fixture, &owner).await.unwrap();
    let handle = handle();
    let result = with_pinned_sandbox_owner_renewal(
        &handle,
        &acknowledgement,
        async {
            let issued = fixture
                .transport
                .challenge_sandbox_owner(&handle, &owner, false)
                .await?;
            let wrong = SandboxOwnerConfirmation {
                owner: owner.clone(),
                nonce: uuid::Uuid::new_v4().to_string(),
            };
            assert!(matches!(
                fixture
                    .transport
                    .confirm_sandbox_owner(&handle, &wrong)
                    .await,
                Err(AdapterError::AccessRevoked)
            ));
            let right = SandboxOwnerConfirmation {
                owner,
                nonce: issued.nonce,
            };
            fixture
                .transport
                .confirm_sandbox_owner(&handle, &right)
                .await?;
            assert!(matches!(
                fixture
                    .transport
                    .confirm_sandbox_owner(&handle, &right)
                    .await,
                Err(AdapterError::AccessRevoked)
            ));
            Ok(())
        },
        std::convert::identity,
    )
    .await;
    result.unwrap();
    assert_eq!(
        fixture
            .state
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|request| request.starts_with("POST /runtime/manager-ownership/confirm "))
            .count(),
        2
    );
    fixture.transport.retire(&handle).await.unwrap();
    fixture.drained().await;
}

#[tokio::test]
async fn renewal_never_reconnects_after_its_challenge() {
    let fixture = fixture().await;
    let owner = owner();
    let acknowledgement = exchange(&fixture, &owner).await.unwrap();
    let runtime = handle();
    let result = with_pinned_sandbox_owner_renewal(
        &runtime,
        &acknowledgement,
        async {
            let challenge = fixture
                .transport
                .challenge_sandbox_owner(&runtime, &owner, false)
                .await?;
            fixture.state.stop_forwarders.notify_waiters();
            fixture.drained().await;
            fixture
                .transport
                .confirm_sandbox_owner(
                    &runtime,
                    &SandboxOwnerConfirmation {
                        owner: owner.clone(),
                        nonce: challenge.nonce,
                    },
                )
                .await
        },
        std::convert::identity,
    )
    .await;
    assert!(result.is_err());
    assert_eq!(fixture.state.opened.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn cold_renewal_uses_the_fully_checked_exchange() {
    let fixture = fixture().await;
    let owner = owner();
    let ack = SandboxOwnerAcknowledgement {
        owner: owner.clone(),
    };
    assert_eq!(fixture.state.opened.load(Ordering::SeqCst), 0);
    let renewed = tokio::time::timeout(
        Duration::from_secs(2),
        with_pinned_sandbox_owner_renewal(
            &handle(),
            &ack,
            exchange(&fixture, &owner),
            std::convert::identity,
        ),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(renewed, ack);
    assert_eq!(fixture.state.opened.load(Ordering::SeqCst), 1);
    assert!(fixture.state.pod_reads.load(Ordering::SeqCst) >= 3);
    fixture.transport.retire(&handle()).await.unwrap();
    fixture.drained().await;
}

#[tokio::test]
async fn prepared_revive_reserves_two_streams_through_sibling_contention_and_cancellation() {
    use native_pool::NativeHttpLane::{Control, Ownership, Status};

    let cancelled = fixture().await;
    let admitted = owner();
    let runtime = handle();
    cancelled
        .state
        .hold_next_upgrade
        .store(true, Ordering::SeqCst);
    {
        let open = cancelled
            .transport
            .prepare_revive_receiver_streams(&runtime, &admitted.runtime);
        tokio::pin!(open);
        tokio::select! {
            () = cancelled.state.preparation_entered.notified() => {}
            other = &mut open => panic!("opening returned before the held upgrade: {}", other.is_ok()),
        }
    }
    cancelled.state.preparation_release.notify_one();
    cancelled.transport.retire(&runtime).await.unwrap();
    cancelled.drained().await;
    assert_eq!(cancelled.state.runtime_bytes.load(Ordering::SeqCst), 0);

    let fixture = fixture().await;
    let prepared = fixture
        .transport
        .prepare_revive_receiver_streams(&runtime, &admitted.runtime)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(fixture.state.opened.load(Ordering::SeqCst), 2);
    assert!(fixture.state.requests.lock().unwrap().is_empty());
    assert!(matches!(
        fixture
            .transport
            .prepare_revive_receiver_streams(&runtime, &admitted.runtime)
            .await,
        Err(AdapterError::AccessRevoked)
    ));
    let endpoint = fixture.endpoint().await;
    let (ownership, control) = {
        let state = fixture.transport.state.lock().await;
        (
            state.native_http[&(runtime.clone(), Ownership)].clone(),
            state.native_http[&(runtime.clone(), Control)].clone(),
        )
    };
    assert!(ownership.is_checked_out() && control.is_checked_out());
    // Drop the inspection Arcs. A live sibling must be excluded by the
    // reservation itself, even before a Sandbox owner scope exists.
    let weak_ownership = Arc::downgrade(&ownership);
    let weak_control = Arc::downgrade(&control);
    drop((ownership, control));
    let sibling = fixture
        .transport
        .native_slot_for(&endpoint, Status)
        .await
        .unwrap();
    assert!(!Arc::ptr_eq(&sibling, &weak_ownership.upgrade().unwrap()));
    assert!(!Arc::ptr_eq(&sibling, &weak_control.upgrade().unwrap()));
    assert_eq!(fixture.state.opened.load(Ordering::SeqCst), 2);
    drop(sibling);
    drop(prepared);
    fixture.transport.retire(&runtime).await.unwrap();
    fixture.drained().await;
}

fn admitted_reopen(owner: &SandboxTransportOwner) -> crate::hosted::live::HostedMutation {
    let request = crate::wire::FencedRequest::new_v4(
        7,
        crate::wire::v4::RestoreAndReopenBatchPayload {
            rt_op_id: "b".repeat(64),
            credential: crate::wire::v4::CredentialPlan {
                value: crate::RuntimeCredential::new("fixture"),
                custody_generation: Some(1),
                github_route: None,
            },
            pending_dir_tombstones: Vec::new(),
            agents: Vec::new(),
        },
        crate::wire::v4::MutationProvenance {
            originating_fence: 7,
            runtime: owner.runtime.clone(),
            workspace_id: None,
        },
    );
    crate::hosted::live::HostedMutation::RestoreAndReopen(request)
}

#[tokio::test]
async fn prepared_revive_refreshes_warm_control_and_refuses_a_replaced_pod() {
    use crate::hosted::live::{
        qualify_prepared_revive_receiver, with_acknowledged_sandbox_owner, HostedMutationReceipt,
        PreparedReviveReceiver,
    };

    let admitted = owner();
    let runtime = handle();
    for (replaced, queued, expired, expires_in_placement) in [
        (false, false, false, false),
        (true, false, false, false),
        (false, true, false, false),
        (false, false, true, false),
        (false, false, false, true),
    ] {
        let fixture = fixture().await;
        fixture
            .transport
            .exchange(&runtime, RequestFrame::Resources)
            .await
            .unwrap();
        let prepared = fixture
            .transport
            .prepare_revive_receiver_streams(&runtime, &admitted.runtime)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(fixture.state.opened.load(Ordering::SeqCst), 2);
        let result = prepared
            .run(async {
                let ack = exchange(&fixture, &admitted).await?;
                let reads = fixture.state.pod_reads.load(Ordering::SeqCst);
                qualify_prepared_revive_receiver(
                    &ack,
                    async {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                        assert_eq!(fixture.state.pod_reads.load(Ordering::SeqCst), reads);
                        fixture.state.replaced.store(replaced, Ordering::SeqCst);
                        Ok(Some(()))
                    },
                    std::convert::identity,
                )
                .await?;
                assert_eq!(fixture.state.pod_reads.load(Ordering::SeqCst), reads + 1);
                let until = tokio::time::Instant::now()
                    + match (expired, expires_in_placement) {
                        (true, _) => Duration::ZERO,
                        (_, true) => Duration::from_millis(20),
                        _ => Duration::from_secs(1),
                    };
                if expires_in_placement {
                    crate::hosted::live::bind_prepared_revive_placement(move || {
                        while tokio::time::Instant::now() < until {
                            std::thread::yield_now();
                        }
                        true
                    });
                }
                crate::hosted::live::arm_prepared_revive_send(until);
                let request = admitted_reopen(&admitted);
                let expected_key = "b".repeat(64);
                let _wait = if queued {
                    Some(fixture.transport.state.lock().await)
                } else {
                    None
                };
                let response = with_acknowledged_sandbox_owner(
                    &runtime,
                    &ack,
                    PreparedReviveReceiver::send(
                        fixture.transport.exchange_mutation(&runtime, &request),
                    ),
                )
                .await?;
                let HostedMutationReceipt::RestoreAndReopen(receipt) = response else {
                    panic!("expected exact Reopen receipt");
                };
                assert_eq!(receipt.receipt.rt_op_id, expected_key);
                Ok::<_, AdapterError>(())
            })
            .await;
        if replaced {
            assert!(
                matches!(result, Err(AdapterError::AccessRevoked)),
                "{result:?}"
            );
        } else if queued || expired || expires_in_placement {
            assert!(
                matches!(result, Err(AdapterError::Unavailable(_))),
                "{result:?}"
            );
        } else {
            result.unwrap();
        }
        let posts = fixture
            .state
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|request| request.starts_with("POST /runtime/restore-reopen-batch "))
            .count();
        assert_eq!(
            posts,
            usize::from(!replaced && !queued && !expired && !expires_in_placement)
        );
        assert_eq!(fixture.state.opened.load(Ordering::SeqCst), 2);
        fixture.transport.retire(&runtime).await.unwrap();
        fixture.drained().await;
    }
}

#[tokio::test]
async fn prepared_revive_checks_pod_after_nonce_and_preconfirm_custody() {
    let fixture = fixture().await;
    let admitted = owner();
    let runtime = handle();
    let prepared = fixture
        .transport
        .prepare_revive_receiver_streams(&runtime, &admitted.runtime)
        .await
        .unwrap()
        .unwrap();
    let result = prepared
        .run(async {
            let reads = fixture.state.pod_reads.load(Ordering::SeqCst);
            let nonce = fixture
                .transport
                .challenge_sandbox_owner(&runtime, &admitted, false)
                .await?
                .nonce;
            assert_eq!(fixture.state.pod_reads.load(Ordering::SeqCst), reads);
            crate::hosted::live::bind_prepared_revive_placement(|| true);
            // The incumbent is replaced during the caller's durable read.
            fixture.state.replaced.store(true, Ordering::SeqCst);
            crate::hosted::live::arm_prepared_revive_confirm(
                tokio::time::Instant::now() + Duration::from_secs(1),
            );
            let refused = fixture
                .transport
                .confirm_sandbox_owner(
                    &runtime,
                    &SandboxOwnerConfirmation {
                        owner: admitted,
                        nonce,
                    },
                )
                .await;
            assert_eq!(fixture.state.pod_reads.load(Ordering::SeqCst), reads + 1);
            refused
        })
        .await;
    assert!(
        matches!(result, Err(AdapterError::AccessRevoked)),
        "{result:?}"
    );
    let requests = fixture.state.requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].starts_with("POST /runtime/manager-ownership/challenge "));
    drop(requests);
    fixture.transport.retire(&runtime).await.unwrap();
    fixture.drained().await;
}

#[tokio::test]
async fn prepared_revive_keeps_control_while_ownership_renews_twice() {
    use crate::hosted::live::{
        qualify_prepared_revive_receiver, with_acknowledged_sandbox_owner, PreparedReviveReceiver,
    };

    let fixture = fixture().await;
    let admitted = owner();
    let runtime = handle();
    let prepared = fixture
        .transport
        .prepare_revive_receiver_streams(&runtime, &admitted.runtime)
        .await
        .unwrap()
        .unwrap();
    prepared
        .run(async {
            let ack = exchange(&fixture, &admitted).await.unwrap();
            qualify_prepared_revive_receiver(&ack, async { Ok(Some(())) }, std::convert::identity)
                .await
                .unwrap();
            fixture.state.hold_response.store(true, Ordering::SeqCst);
            crate::hosted::live::arm_prepared_revive_send(
                tokio::time::Instant::now() + Duration::from_secs(1),
            );
            let request = admitted_reopen(&admitted);
            let effect = with_acknowledged_sandbox_owner(
                &runtime,
                &ack,
                PreparedReviveReceiver::send(
                    fixture.transport.exchange_mutation(&runtime, &request),
                ),
            );
            let renew = async {
                wait_for_request(&fixture, "POST /runtime/restore-reopen-batch ").await;
                for count in 1..=2 {
                    let renewed = with_pinned_sandbox_owner_renewal(
                        &runtime,
                        &ack,
                        exchange(&fixture, &admitted),
                        std::convert::identity,
                    )
                    .await
                    .unwrap();
                    assert_eq!(renewed, ack);
                    assert_eq!(fixture.state.opened.load(Ordering::SeqCst), 2);
                    if count == 2 {
                        fixture.state.hold_response.store(false, Ordering::SeqCst);
                    }
                }
            };
            let (response, ()) = tokio::time::timeout(Duration::from_secs(2), async {
                tokio::join!(effect, renew)
            })
            .await
            .expect("no self-queue behind the Ownership preparation");
            response.unwrap();
        })
        .await;
    let requests = fixture.state.requests.lock().unwrap();
    assert_eq!(
        requests
            .iter()
            .filter(|request| request.starts_with("POST /runtime/restore-reopen-batch "))
            .count(),
        1
    );
    assert_eq!(
        requests
            .iter()
            .filter(|request| request.starts_with("POST /runtime/manager-ownership/confirm "))
            .count(),
        3
    );
    drop(requests);
    fixture.transport.retire(&runtime).await.unwrap();
    fixture.drained().await;
}

#[tokio::test]
async fn prepared_revive_uses_the_ordinary_path_for_an_uncacheable_incarnation() {
    let fixture = fixture().await;
    fixture
        .state
        .missing_incarnation
        .store(true, Ordering::SeqCst);
    let admitted = owner();
    let runtime = handle();
    assert!(fixture
        .transport
        .prepare_revive_receiver_streams(&runtime, &admitted.runtime)
        .await
        .unwrap()
        .is_none());
    assert_eq!(fixture.state.opened.load(Ordering::SeqCst), 0);
    assert!(fixture.state.requests.lock().unwrap().is_empty());
    let ack = exchange(&fixture, &admitted).await.unwrap();
    assert_eq!(ack.owner, admitted);
    assert_eq!(fixture.state.opened.load(Ordering::SeqCst), 2);
    fixture.transport.retire(&runtime).await.unwrap();
    fixture.drained().await;
}

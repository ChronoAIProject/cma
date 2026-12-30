use super::*;
use crate::hosted::with_pinned_sandbox_owner_renewal;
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
        .challenge_sandbox_owner(&handle(), owner)
        .await?;
    let challenged = tokio::time::Instant::now();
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
            crate::hosted::with_acknowledged_sandbox_owner(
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
                .challenge_sandbox_owner(&runtime, &owner)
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
                .challenge_sandbox_owner(&runtime, &owner)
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

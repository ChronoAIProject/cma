use super::*;

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!("cma-owner-test-{}", uuid::Uuid::new_v4())))
    }
    fn registry(&self) -> ManagerOwnership {
        ManagerOwnership::new(self.0.clone())
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if self.0.exists() {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }
}

fn owner(epoch: u64) -> TransportOwner {
    TransportOwner {
        protocol: OWNER_PROTOCOL_VERSION,
        agent_id: "agent".into(),
        instance_id: format!("instance-{epoch}"),
        epoch,
    }
}

async fn confirm(registry: &ManagerOwnership, owner: TransportOwner) {
    let challenge = registry.challenge(owner.clone()).await.unwrap();
    // Production renews Mongo here. Its later lease cannot expire before the
    // receiver deadline measured when this challenge was issued.
    let response = registry
        .confirm(OwnerConfirmation {
            owner: owner.clone(),
            nonce: challenge.nonce,
        })
        .await
        .unwrap();
    assert_eq!(response.owner, owner);
}

#[tokio::test]
async fn incompatible_protocol_is_rejected_and_legacy_sessions_do_not_exhaust_cache() {
    let fixture = Fixture::new();
    let registry = fixture.registry();
    let mut incompatible = owner(1);
    incompatible.protocol = OWNER_PROTOCOL_VERSION + 1;
    assert!(registry.challenge(incompatible).await.is_err());
    for index in 0..=MAX_GATES {
        let session = registry
            .session(&format!("legacy-{index}"), None)
            .await
            .unwrap();
        assert!(session.permit().await.is_ok());
    }
    assert!(
        !fixture.0.exists(),
        "legacy traffic never persists ownership metadata"
    );
    confirm(&registry, owner(1)).await;
    assert!(registry.session("agent", None).await.is_err());
}

#[tokio::test(start_paused = true)]
async fn challenge_deadline_rejects_delayed_confirmation_without_clock_synchronization() {
    let fixture = Fixture::new();
    let registry = fixture.registry();
    let challenge = registry.challenge(owner(1)).await.unwrap();
    tokio::time::advance(Duration::from_millis(RECEIVER_LEASE_MS)).await;
    assert!(registry
        .confirm(OwnerConfirmation {
            owner: owner(1),
            nonce: challenge.nonce
        })
        .await
        .is_err());
    assert!(registry.session("agent", Some(owner(1))).await.is_err());
    assert!(
        !fixture.0.exists(),
        "an unconfirmed lease writes no authority record"
    );
}

#[tokio::test(start_paused = true)]
async fn two_and_three_owners_fence_old_sessions_and_stale_output_acknowledgements() {
    for count in [2, 3] {
        let fixture = Fixture::new();
        let registry = fixture.registry();
        let output = crate::bridge::OutputRetention::default();
        output.retain(b"terminal-frame").await;
        let mut previous = Vec::new();
        for epoch in 1..=count {
            confirm(&registry, owner(epoch)).await;
            let current = registry.session("agent", Some(owner(epoch))).await.unwrap();
            for old in &previous {
                assert!(!acknowledge(old, &output).await);
            }
            assert_eq!(output.snapshot(0).await.unwrap().frames.len(), 1);
            previous.push(current);
        }
        assert!(acknowledge(previous.last().unwrap(), &output).await);
        assert!(output.snapshot(0).await.unwrap().frames.is_empty());
    }
}

async fn acknowledge(session: &OwnerSession, output: &crate::bridge::OutputRetention) -> bool {
    let Ok(_permit) = session.permit().await else {
        return false;
    };
    output.acknowledge(output.stream_id(), 1).await
}

#[tokio::test(start_paused = true)]
async fn takeover_waits_for_effect_in_progress_and_rechecks_queued_input() {
    use std::{
        future::{poll_fn, Future},
        task::Poll,
    };
    let fixture = Fixture::new();
    let registry = Arc::new(fixture.registry());
    confirm(&registry, owner(1)).await;
    let old = registry.session("agent", Some(owner(1))).await.unwrap();
    let challenge = registry.challenge(owner(2)).await.unwrap();
    let permit = old.permit().await.unwrap();
    let mut takeover = Box::pin(registry.confirm(OwnerConfirmation {
        owner: owner(2),
        nonce: challenge.nonce,
    }));
    poll_fn(|cx| {
        assert!(takeover.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
    let mut queued_old_input = Box::pin(old.permit());
    poll_fn(|cx| {
        assert!(queued_old_input.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
    drop(permit);
    takeover.await.unwrap();
    assert!(queued_old_input.await.is_err());
    assert!(old.permit().await.is_err());
    assert!(registry.session("agent", Some(owner(2))).await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn cancelled_agent_takeover_preserves_unused_nonce_until_its_lease_expires() {
    use futures_util::FutureExt as _;
    for expire in [false, true] {
        let fixture = Fixture::new();
        let registry = fixture.registry();
        confirm(&registry, owner(1)).await;
        let first = registry.session("agent", Some(owner(1))).await.unwrap();
        let permit = first.permit().await.unwrap();
        let request = OwnerConfirmation {
            owner: owner(2),
            nonce: registry.challenge(owner(2)).await.unwrap().nonce,
        };
        // Drop the confirm while it waits for the original effect to drain.
        assert!(registry.confirm(request.clone()).now_or_never().is_none());
        assert!(first.is_superseded());
        if expire {
            tokio::time::advance(Duration::from_millis(RECEIVER_LEASE_MS)).await;
        }
        drop(permit);
        assert_eq!(
            registry.confirm(request.clone()).await.is_ok(),
            !expire,
            "an unused Agent nonce remains retryable until its issue-time deadline"
        );
        assert!(registry.confirm(request).await.is_err());
        assert_eq!(
            registry.session("agent", Some(owner(2))).await.is_ok(),
            !expire
        );
    }
}

#[tokio::test(start_paused = true)]
async fn same_epoch_renewal_is_not_blocked_by_a_long_running_control_effect() {
    let fixture = Fixture::new();
    let registry = fixture.registry();
    confirm(&registry, owner(1)).await;
    let session = registry.session("agent", Some(owner(1))).await.unwrap();
    let permit = session.permit().await.unwrap();
    let half_lease = Duration::from_millis(RECEIVER_LEASE_MS / 2);
    tokio::time::advance(half_lease).await;
    confirm(&registry, owner(1)).await;
    // Cross the original deadline while remaining inside the renewed lease.
    tokio::time::advance(half_lease + Duration::from_millis(1)).await;
    drop(permit);
    assert!(session.permit().await.is_ok());
    tokio::time::advance(half_lease - Duration::from_millis(1)).await;
    assert!(session.permit().await.is_err());
}

#[tokio::test(start_paused = true)]
async fn revocation_is_permanent_for_epoch_and_restart_preserves_watermark_without_lease() {
    let fixture = Fixture::new();
    let registry = fixture.registry();
    confirm(&registry, owner(3)).await;
    let old = registry.session("agent", Some(owner(3))).await.unwrap();
    registry.revoke(owner(3)).await.unwrap();
    assert!(old.permit().await.is_err());
    assert!(registry.challenge(owner(3)).await.is_err());
    let restarted = fixture.registry();
    assert!(restarted.session("agent", Some(owner(3))).await.is_err());
    assert!(restarted.challenge(owner(2)).await.is_err());
    assert!(restarted.challenge(owner(3)).await.is_err());
    confirm(&restarted, owner(4)).await;
    assert!(restarted.session("agent", Some(owner(4))).await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn a_confirmed_epoch_cannot_downgrade_after_expiry_or_restart() {
    let fixture = Fixture::new();
    let registry = fixture.registry();
    let original = registry.session("agent", None).await.unwrap();
    assert!(original.permit().await.is_ok());
    assert!(!fixture.0.exists());
    confirm(&registry, owner(1)).await;
    assert!(original.permit().await.is_err());
    tokio::time::advance(Duration::from_millis(RECEIVER_LEASE_MS)).await;
    assert!(registry.session("agent", None).await.is_err());
    assert!(registry.session("agent", Some(owner(1))).await.is_err());

    let restarted = fixture.registry();
    assert!(restarted.session("agent", None).await.is_err());
    assert!(restarted.session("agent", Some(owner(1))).await.is_err());
    confirm(&restarted, owner(2)).await;
    assert!(restarted.session("agent", Some(owner(2))).await.is_ok());
    assert!(original.permit().await.is_err());
    assert!(restarted.challenge(owner(1)).await.is_err());
}

#[tokio::test]
async fn stale_staging_and_a_historical_downgrade_cannot_replace_the_watermark() {
    let fixture = Fixture::new();
    let registry = fixture.registry();
    confirm(&registry, owner(3)).await;
    let path = registry.gate(Scope::Agent("agent")).unwrap().path.clone();
    let mut retired = persistence::load(&path, Scope::Agent("agent")).unwrap();
    retired.required = false;
    retired.retired = true;
    std::fs::write(&path, serde_json::to_vec(&retired).unwrap()).unwrap();
    let staging = path.with_extension("json.staging");
    std::fs::write(&staging, b"interrupted write").unwrap();

    let restarted = fixture.registry();
    assert!(restarted.session("agent", None).await.is_err());
    assert!(restarted.challenge(owner(3)).await.is_err());
    confirm(&restarted, owner(4)).await;
    assert!(!staging.exists());
    assert!(fixture.registry().challenge(owner(3)).await.is_err());
}

#[tokio::test(start_paused = true)]
async fn sandbox_ownership_nonce_expires_and_same_epoch_cannot_change_member() {
    let registry = Fixture::new();
    let registry = registry.registry();
    let owner = SandboxTransportOwner {
        protocol: OWNER_PROTOCOL_VERSION,
        runtime: layer3_adapter::wire::v4::RuntimeIdentity {
            sandbox_id: "test-sandbox".into(),
            generation: 1,
            home_identity: "a".repeat(43),
            boot_id: "test-boot".into(),
        },
        instance_id: "member-one".into(),
        epoch: 9,
    };
    let expired = registry.challenge_sandbox(owner.clone()).await.unwrap();
    assert_eq!(expired.nonce_valid_for_ms, SANDBOX_OWNER_CHALLENGE_TTL_MS);
    tokio::time::advance(Duration::from_millis(expired.nonce_valid_for_ms)).await;
    assert!(registry
        .confirm_sandbox(SandboxOwnerConfirmation {
            owner: owner.clone(),
            nonce: expired.nonce,
        })
        .await
        .is_err());
    let active = registry.challenge_sandbox(owner.clone()).await.unwrap();
    let confirmation = SandboxOwnerConfirmation {
        owner: owner.clone(),
        nonce: active.nonce,
    };
    assert_eq!(
        registry
            .confirm_sandbox(confirmation.clone())
            .await
            .unwrap()
            .owner,
        owner
    );
    assert!(registry.confirm_sandbox(confirmation).await.is_err());
    let alternate = SandboxTransportOwner {
        instance_id: "member-two".into(),
        ..owner
    };
    assert!(registry.challenge_sandbox(alternate).await.is_err());
}

#[tokio::test(start_paused = true)]
async fn confirmed_sandbox_survives_delay_but_never_reuses_unconfirmed_custody() {
    let fixture = Fixture::new();
    let registry = fixture.registry();
    let owner = SandboxTransportOwner {
        protocol: OWNER_PROTOCOL_VERSION,
        runtime: layer3_adapter::wire::v4::RuntimeIdentity {
            sandbox_id: "sandbox".into(),
            generation: 1,
            home_identity: "a".repeat(43),
            boot_id: "test-boot".into(),
        },
        instance_id: "member".into(),
        epoch: 1,
    };
    async fn bind(registry: &ManagerOwnership, owner: &SandboxTransportOwner) -> Result<()> {
        let challenge = registry.challenge_sandbox(owner.clone()).await?;
        registry
            .confirm_sandbox(SandboxOwnerConfirmation {
                owner: owner.clone(),
                nonce: challenge.nonce,
            })
            .await?;
        Ok(())
    }
    bind(&registry, &owner).await.unwrap();
    let old = registry
        .sandbox_session("sandbox", Some(owner.clone()))
        .await
        .unwrap();
    let permit = old.permit().await.unwrap();
    tokio::time::advance(Duration::from_secs(31)).await;
    old.check_current()
        .await
        .expect("delayed result is still owned");
    drop(permit);
    old.permit()
        .await
        .expect("same receiver still admits queued work");

    let next = SandboxTransportOwner {
        epoch: 2,
        instance_id: "successor".into(),
        ..owner.clone()
    };
    let staging_path = fixture.0.join("sandbox.json.staging");
    std::fs::create_dir(&staging_path).unwrap();
    assert_eq!(
        bind(&registry, &next).await.unwrap_err().code,
        "manager_ownership_record_invalid"
    );
    assert!(old.permit().await.is_err());
    assert!(registry
        .sandbox_session("sandbox", Some(next.clone()))
        .await
        .is_err());
    std::fs::remove_dir(staging_path).unwrap();
    bind(&registry, &next).await.unwrap();
    assert!(registry
        .sandbox_session("sandbox", Some(next.clone()))
        .await
        .is_ok());
    assert!(old.permit().await.is_err());
    let restarted = fixture.registry();
    assert!(restarted
        .sandbox_session("sandbox", Some(next.clone()))
        .await
        .is_err());
    assert!(restarted.sandbox_session("sandbox", None).await.is_err());
    bind(&restarted, &next).await.unwrap();
    restarted.revoke_sandbox(next.clone()).await.unwrap();
    assert!(restarted
        .sandbox_session("sandbox", Some(next.clone()))
        .await
        .is_err());
    assert!(restarted.challenge_sandbox(next).await.is_err());
}

#[tokio::test]
#[ignore = "ownership contract subprocess driven by CMA lifecycle tests"]
async fn sandbox_incarnation_contract() {
    let owners: Vec<SandboxTransportOwner> =
        serde_json::from_reader(std::io::stdin().lock()).unwrap();
    assert!(owners.len() >= 2);

    async fn bind(registry: &ManagerOwnership, owner: SandboxTransportOwner) -> Result<()> {
        let challenge = registry.challenge_sandbox(owner.clone()).await?;
        let acknowledgement = registry
            .confirm_sandbox(SandboxOwnerConfirmation {
                owner: owner.clone(),
                nonce: challenge.nonce,
            })
            .await?;
        assert_eq!(acknowledgement.owner, owner);
        Ok(())
    }

    let fixture = Fixture::new();
    bind(&fixture.registry(), owners[0].clone()).await.unwrap();
    for pair in owners.windows(2) {
        let previous = &pair[0];
        let next = &pair[1];
        assert_eq!(previous.runtime.sandbox_id, next.runtime.sandbox_id);
        assert_eq!(previous.runtime.home_identity, next.runtime.home_identity);
        assert_ne!(previous.runtime.boot_id, next.runtime.boot_id);
        let replacement = fixture.registry();
        let mut stale = next.clone();
        stale.epoch = previous.epoch;
        assert_eq!(
            bind(&replacement, stale).await.unwrap_err().code,
            "manager_ownership_stale"
        );
        bind(&replacement, next.clone())
            .await
            .unwrap_or_else(|error| panic!("replacement ownership rejected: {}", error.code));
        let sandbox = &next.runtime.sandbox_id;
        assert!(replacement
            .sandbox_session(sandbox, Some(next.clone()))
            .await
            .is_ok());
        assert_eq!(
            bind(&replacement, previous.clone()).await.unwrap_err().code,
            "manager_ownership_stale"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn supersession_signals_higher_epoch_and_revocation_without_cancelling_refresh() {
    use std::{
        future::{poll_fn, Future},
        task::Poll,
    };
    let fixture = Fixture::new();
    let registry = Arc::new(fixture.registry());
    confirm(&registry, owner(1)).await;
    let old = registry.session("agent", Some(owner(1))).await.unwrap();
    let permit = old.permit().await.unwrap();
    assert!(!old.is_superseded());

    // Same-epoch renewal and invalid confirmations must never mark supersession.
    confirm(&registry, owner(1)).await;
    assert!(!old.is_superseded());
    assert!(registry
        .confirm(OwnerConfirmation {
            owner: owner(2),
            nonce: "unknown-nonce".into(),
        })
        .await
        .is_err());
    assert!(!old.is_superseded());

    // A validated higher-epoch confirmation signals supersession before effects drain.
    let challenge = registry.challenge(owner(2)).await.unwrap();
    let mut superseded = Box::pin(old.superseded());
    let mut takeover = Box::pin(registry.confirm(OwnerConfirmation {
        owner: owner(2),
        nonce: challenge.nonce,
    }));
    poll_fn(|cx| {
        assert!(takeover.as_mut().poll(cx).is_pending());
        assert!(superseded.as_mut().poll(cx).is_ready());
        Poll::Ready(())
    })
    .await;
    assert!(old.is_superseded());
    drop(permit);
    takeover.await.unwrap();

    // The newly confirmed owner is active until explicitly revoked or superseded.
    let next = registry.session("agent", Some(owner(2))).await.unwrap();
    let next_permit = next.permit().await.unwrap();
    assert!(!next.is_superseded());
    let mut next_superseded = Box::pin(next.superseded());
    let mut revoke = Box::pin(registry.revoke(owner(2)));
    poll_fn(|cx| {
        assert!(revoke.as_mut().poll(cx).is_pending());
        assert!(next_superseded.as_mut().poll(cx).is_ready());
        Poll::Ready(())
    })
    .await;
    assert!(next.is_superseded());
    drop(next_permit);
    revoke.await.unwrap();
}

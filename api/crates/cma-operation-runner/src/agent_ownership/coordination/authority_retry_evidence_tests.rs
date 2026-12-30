use super::*;
use cma_sandbox_adapter::owner_protocol::{
    OwnershipFailure, OwnershipPhase, ReceiverRevocation, TransportAuthority,
};

fn authority() -> Arc<Authority> {
    Authority::new(
        OwnershipToken {
            agent_id: cma_types::AgentId("agent".into()),
            instance_id: "manager".into(),
            epoch: 1,
            protocol: 1,
        },
        Instant::now() + std::time::Duration::from_secs(30),
    )
}

struct Receiver;
#[async_trait::async_trait]
impl ReceiverRevocation for Receiver {
    fn identity(&self) -> String {
        "receiver".into()
    }
    async fn revoke(&self) -> cma_sandbox_adapter::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn retry_evidence_is_independent_of_disabled_diagnostics_and_survives_cancellation() {
    for enabled in [false, true] {
        let authority = authority();
        let evidence = enabled.then(|| authority.observe_retry_evidence().unwrap());
        let cause = OwnershipFailure::http(OwnershipPhase::Challenge, 404);
        let result = authority
            .run(async {
                authority.record_failure_and_revoke(cause).await;
                std::future::pending::<()>().await;
            })
            .await;
        assert!(result.is_err());
        assert!(!authority.is_current());
        assert!(authority.receiver_failure().is_none());
        assert_eq!(authority.retry_evidence.get().is_some(), enabled);
        if let Some(evidence) = evidence {
            assert_eq!(evidence.first_failure().unwrap().failure(), cause);
            authority
                .record_failure(OwnershipFailure::http(OwnershipPhase::Revoke, 403))
                .await;
            assert_eq!(evidence.first_failure().unwrap().failure(), cause);
        }
    }
}

#[tokio::test]
async fn observer_cannot_be_installed_after_receiver_registration() {
    let authority = authority();
    authority.register_receiver(Arc::new(Receiver)).unwrap();
    assert!(authority.observe_retry_evidence().is_none());
    assert!(authority.retry_evidence.get().is_none());
}

#[tokio::test(start_paused = true)]
async fn challenged_renewal_preserves_the_error_and_retains_the_rejected_write() {
    use crate::agent_ownership::coordination::OwnershipLease;

    for (field, expected) in [
        ("agent", "renewal returned a different ownership token"),
        ("instance", "renewal returned a different ownership token"),
        ("epoch", "renewal returned a different ownership token"),
        ("protocol", "renewal returned a different ownership token"),
        ("deadline", "renewal returned an invalid deadline"),
    ] {
        let authority = authority();
        let mut changed = authority.token.clone();
        match field {
            "agent" => changed.agent_id = cma_types::AgentId("other-agent".into()),
            "instance" => changed.instance_id = "other-manager".into(),
            "epoch" => changed.epoch = 2,
            "protocol" => changed.protocol = 2,
            "deadline" => (),
            _ => unreachable!(),
        }
        let until = authority.established_deadline().unwrap();
        let first = authority
            .renew_challenged_owner(
                Box::pin(async move {
                    Ok(Some(OwnershipLease {
                        token: changed,
                        expires_at_ms: 0,
                    }))
                }),
                until,
            )
            .await;
        assert_eq!(first, Err(OwnershipError::Invalid(expected.into())));
        let retained = authority
            .renew_challenged_owner(
                Box::pin(async { panic!("a rejected renewal must retain the first write") }),
                until,
            )
            .await;
        assert_eq!(retained, first);
    }
}

#[tokio::test(start_paused = true)]
async fn challenged_renewal_replaces_a_valid_write_and_refuses_revoked_authority() {
    use crate::agent_ownership::coordination::OwnershipLease;

    let authority = authority();
    let until = authority.established_deadline().unwrap();
    for expires_at_ms in [1, 2] {
        let receipt = OwnershipLease {
            token: authority.token.clone(),
            expires_at_ms,
        };
        let reply = receipt.clone();
        assert_eq!(
            authority
                .renew_challenged_owner(Box::pin(async { Ok(Some(reply)) }), until)
                .await,
            Ok(receipt),
        );
    }
    authority.revoke();
    assert_eq!(
        authority
            .renew_challenged_owner(
                Box::pin(async { panic!("revoked authority must refuse before starting a write") }),
                until,
            )
            .await,
        Err(OwnershipError::Stale),
    );
}

#[tokio::test(start_paused = true)]
async fn local_renewal_cannot_revive_expired_or_revoked_authority() {
    use std::time::Duration;

    let live = authority();
    let now = Instant::now();
    let next = now + Duration::from_secs(1);
    assert_eq!(live.renew_until(next), Ok(()));
    assert_eq!(live.established_deadline(), Some(next));
    assert_eq!(live.renew_until(now), Err(OwnershipError::Stale));
    assert_eq!(live.first_retirement_source(), Some("renewal_deadline"));
    assert_eq!(live.renew_until(next), Err(OwnershipError::Stale));
    assert_eq!(live.first_retirement_source(), Some("renewal_deadline"));

    let expired = Authority::new(live.token.clone(), now);
    assert_eq!(expired.renew_until(next), Err(OwnershipError::Stale));
    assert_eq!(expired.first_retirement_source(), Some("lease_expired"));
}

#[tokio::test(start_paused = true)]
async fn authority_expiry_at_the_cutoff_precedes_revocation_and_retirement() {
    use crate::agent_ownership::coordination::RetirementIntent;

    let token = authority().token.clone();
    let span = std::time::Duration::from_millis(1);
    let cutoff = Instant::now() + span;
    let revoke_before = Authority::new(token.clone(), cutoff);
    let revoke_at = Authority::new(token.clone(), cutoff);
    let retire_at = Authority::new(token.clone(), cutoff);
    let cancel_before = Authority::new(token.clone(), cutoff);
    let cancel_at = Authority::new(token.clone(), cutoff);
    let retained_retirement = Authority::new(token, cutoff);
    revoke_before.revoke();
    assert_eq!(
        revoke_before.first_retirement_source(),
        Some("explicit_revocation")
    );
    retained_retirement
        .begin_retirement(RetirementIntent::Cooperative)
        .unwrap();
    assert_eq!(
        cancel_before.cancel_receiver_from("first_receiver_notice"),
        ReceiverCancellation::CancelledWhileLive
    );

    tokio::time::advance(span).await;
    revoke_at.revoke();
    assert_eq!(revoke_at.first_retirement_source(), Some("lease_expired"));
    assert_eq!(
        retire_at.begin_retirement(RetirementIntent::Inactive),
        Err(OwnershipError::Stale)
    );
    assert_eq!(retire_at.first_retirement_source(), Some("lease_expired"));
    assert!(!retire_at.is_retiring());
    assert_eq!(
        cancel_at.cancel_receiver_from("receiver_at_cutoff"),
        ReceiverCancellation::NotLive
    );
    assert_eq!(cancel_at.first_retirement_source(), Some("lease_expired"));
    assert_eq!(
        cancel_before.cancel_receiver_from("late_receiver_notice"),
        ReceiverCancellation::AlreadySafelyCancelled
    );
    assert_eq!(
        cancel_before.first_retirement_source(),
        Some("first_receiver_notice")
    );
    retained_retirement
        .begin_retirement(RetirementIntent::Inactive)
        .unwrap();
    assert!(retained_retirement.is_retiring());
    assert_eq!(
        retained_retirement.first_retirement_source(),
        Some("cooperative")
    );
}

#[tokio::test(start_paused = true)]
async fn retry_retirement_requires_the_expired_owners_own_heartbeat() {
    use crate::agent_ownership::coordination::heartbeat_retry::RetryState;
    use std::time::Duration;

    let token = authority().token.clone();
    let now = Instant::now();
    let span = Duration::from_secs(2);
    let cutoff = now + span;
    let marked = Authority::new(token.clone(), cutoff);
    let foreign = Authority::new(token.clone(), cutoff);
    let unmarked = Authority::new(token.clone(), cutoff);
    let renewed = Authority::new(token, cutoff);
    let mut retry = RetryState::default();
    let episode = retry.begin(cutoff).unwrap();
    let generation = episode.generation();
    episode.unavailable(now);
    let proof = episode.proof().unwrap();
    marked.mark_heartbeat(generation);
    foreign.mark_heartbeat(generation + 1);
    renewed.mark_heartbeat(generation);
    renewed.renew_until(cutoff + span).unwrap();
    assert!(!marked.retire_retry_expiry(proof));
    assert!(!marked.retirement_pending());

    tokio::time::advance(span).await;
    assert!(marked.retire_retry_expiry(proof));
    assert!(marked.retirement_pending());
    assert_eq!(marked.first_retirement_source(), Some("lease_expired"));
    assert!(!marked.retire_retry_expiry(proof));
    for owner in [foreign, unmarked] {
        assert!(!owner.retire_retry_expiry(proof));
        assert!(!owner.retirement_pending());
        assert!(!owner.is_retiring());
    }
    tokio::time::advance(span).await;
    assert!(!renewed.retire_retry_expiry(proof));
    assert!(!renewed.retirement_pending());
}

use std::{
    future::pending,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use cma_usage::{
    billing_lease::{deliver_guarded, BillingLease, Clock, DELIVERY_LEASE_SECONDS},
    billing_lease_rules::{billing_claim_loss, billing_lease_clock},
};
use tokio::time::Instant;

struct Lease {
    post_started: bool,
    renew_delay: Duration,
}

#[async_trait::async_trait]
impl BillingLease for Lease {
    type Delivery = ();

    async fn renew(&self, _: &(), now: i64) -> Result<(), &'static str> {
        assert_eq!(now, 1_000);
        tokio::time::sleep(self.renew_delay).await;
        Ok(())
    }

    async fn deliver_claimed(&self, _: &(), clock: &Clock, post_started: &AtomicBool) -> Result<(), &'static str> {
        assert_eq!(clock.now(), 1_000 + self.renew_delay.as_secs() as i64);
        post_started.store(self.post_started, Ordering::Relaxed);
        pending().await
    }
}

#[test]
fn lease_uses_the_exact_signed_clock_and_post_phase() {
    assert_eq!(billing_lease_clock(100, 3), 103);
    assert_eq!(billing_lease_clock(i64::MAX - 1, 2), i64::MAX);
    assert_eq!(billing_lease_clock(i64::MIN, u64::MAX), i64::MIN);
    assert_eq!(billing_lease_clock(100, u64::MAX), 99);
    assert_eq!(billing_claim_loss(false), "billing_claim_lost");
    assert_eq!(billing_claim_loss(true), "provider_outcome_unknown");
}

#[tokio::test(start_paused = true)]
async fn lease_expiry_preserves_the_actual_post_phase() {
    for (post_started, expected) in [
        (false, "billing_claim_lost"),
        (true, "provider_outcome_unknown"),
    ] {
        let lease = Lease { post_started, renew_delay: Duration::ZERO };
        assert_eq!(
            deliver_guarded(&lease, &(), 1_000, Duration::from_secs(150)).await,
            Err(expected)
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_slow_renewal_does_not_extend_the_original_allowance() {
    let lease = Lease { post_started: true, renew_delay: Duration::from_secs(4) };
    let start = Instant::now();
    assert_eq!(
        deliver_guarded(&lease, &(), 1_000, Duration::from_secs(150)).await,
        Err("provider_outcome_unknown")
    );
    assert_eq!(start.elapsed(), Duration::from_secs(DELIVERY_LEASE_SECONDS as u64 - 1));
}

//! Guard one existing billing attempt through the local monotonic deadline.

use crate::billing_lease_rules::{billing_claim_loss, billing_lease_clock};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tokio::time::{Instant, MissedTickBehavior};

pub const RENEW_INTERVAL: Duration = Duration::from_secs(30);
pub const DELIVERY_LEASE_SECONDS: i64 = 120;
const STORE_DEADLINE: Duration = Duration::from_secs(5);
const LEASE_DURATION: Duration = Duration::from_secs(DELIVERY_LEASE_SECONDS as u64);

pub struct Clock {
    wall: i64,
    started: Instant,
}

impl Clock {
    // formal: blocked — Capture the Tokio monotonic baseline immediately after the wall clock read. | billing_lease_boundary::lease_expiry_preserves_the_actual_post_phase
    fn new(wall: i64) -> Self {
        Self { wall, started: Instant::now() }
    }

    // formal: core — Advance the captured clock using the actual elapsed whole seconds. | billing_lease_rules::billing_lease_clock
    pub fn now(&self) -> i64 {
        billing_lease_clock(self.wall, self.started.elapsed().as_secs())
    }
}

#[async_trait::async_trait]
pub trait BillingLease: Sync {
    type Delivery: Sync;

    async fn renew(&self, delivery: &Self::Delivery, now: i64) -> Result<(), &'static str>;
    async fn deliver_claimed(
        &self,
        delivery: &Self::Delivery,
        clock: &Clock,
        post_started: &AtomicBool,
    ) -> Result<(), &'static str>;
}

// formal: blocked — Tokio starts the monotonic allowance before renewal I/O and bounds the driver reply to five seconds. | billing_lease_boundary::a_slow_renewal_does_not_extend_the_original_allowance
async fn renew<L: BillingLease>(
    lease: &L,
    delivery: &L::Delivery,
    clock: &Clock,
) -> Result<Instant, &'static str> {
    let started = Instant::now();
    tokio::time::timeout(STORE_DEADLINE, lease.renew(delivery, clock.now()))
        .await
        .map_err(|_| billing_claim_loss(false))??;
    Ok(started + LEASE_DURATION - Duration::from_secs(1))
}

// formal: core — On timeout or renewal loss classify the actual POST flag while preserving the original biased Tokio select order. | billing_lease_rules::billing_claim_loss
pub async fn deliver_guarded<L: BillingLease>(
    lease: &L,
    delivery: &L::Delivery,
    wall: i64,
    renew_interval: Duration,
) -> Result<(), &'static str> {
    let clock = Clock::new(wall);
    let mut valid_until = renew(lease, delivery, &clock).await?;
    let post_started = AtomicBool::new(false);
    let work = lease.deliver_claimed(delivery, &clock, &post_started);
    tokio::pin!(work);
    let mut heartbeat = tokio::time::interval_at(Instant::now() + renew_interval, renew_interval);
    heartbeat.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let lost = || billing_claim_loss(post_started.load(Ordering::Relaxed));
    loop {
        tokio::select! {
            biased;
            _ = tokio::time::sleep_until(valid_until) => return Err(lost()),
            _ = heartbeat.tick() => {
                valid_until = tokio::time::timeout_at(valid_until, renew(lease, delivery, &clock))
                    .await.map_err(|_| lost())?.map_err(|_| lost())?;
            }
            result = &mut work => return result,
        }
    }
}

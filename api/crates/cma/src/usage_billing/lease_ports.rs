//! Application MongoDB and provider callbacks for the existing billing lease.

use super::{now, Delivery, Exporter};
use cma_usage::billing_lease::{self, BillingLease, RENEW_INTERVAL};
pub(super) use cma_usage::billing_lease::Clock;
use std::{sync::atomic::AtomicBool, time::Duration};

impl Exporter {
    // formal: blocked — The async delivery port supplies the original claim and renewal interval to Usage. | takeover_during_provider_verification_refuses_the_former_workers_post
    pub(super) async fn deliver(&self, delivery: &Delivery) -> Result<(), &'static str> {
        self.deliver_guarded(delivery, RENEW_INTERVAL).await
    }

    // formal: blocked — Supply the original wall clock and MongoDB claim to the guarded Usage delivery. | lost_owner_and_lost_renewal_preserve_unknown_and_replay_exact_provider_ids
    pub(super) async fn deliver_guarded(
        &self,
        delivery: &Delivery,
        renew_interval: Duration,
    ) -> Result<(), &'static str> {
        billing_lease::deliver_guarded(self, delivery, now(), renew_interval).await
    }
}

#[async_trait::async_trait]
impl BillingLease for Exporter {
    type Delivery = Delivery;

    // formal: blocked — Renew the guarded MongoDB claim using the exact worker clock, preserving the original failure. | takeover_during_provider_verification_refuses_the_former_workers_post
    async fn renew(&self, delivery: &Delivery, now: i64) -> Result<(), &'static str> {
        self.store.renew_usage_delivery(delivery, now).await.map_err(|_| "billing_claim_lost")
    }

    // formal: blocked — Pass the Usage attempt clock and actual atomic POST flag through the existing provider delivery future. | lost_owner_and_lost_renewal_preserve_unknown_and_replay_exact_provider_ids
    async fn deliver_claimed(
        &self,
        delivery: &Delivery,
        clock: &Clock,
        post_started: &AtomicBool,
    ) -> Result<(), &'static str> {
        Exporter::deliver_claimed(self, delivery, clock, post_started).await
    }
}

//! Retryable delivery of immutable batches to the existing billing provider.

use crate::{
    billing_lease::{self, BillingLease, Clock, RENEW_INTERVAL},
    billing_payload::{self, FrozenBatch},
    billing_provider_gate::{
        billing_batch_plan, billing_claim, billing_customer, billing_frozen_batch,
        billing_metric_definition, billing_post_reply, billing_reply_bytes,
        billing_standard_charge, billing_subscription, BatchPlan, BillingClaim, FrozenBillingPlan,
        PlanCharge, PostReply, Subscription,
    },
    sandbox_usage::UsageEvent,
};
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use zeroize::Zeroizing;

pub struct BillingProviderConfig {
    pub api_url: reqwest::Url,
    pub api_key: Zeroizing<String>,
    pub plan_code: String,
}

pub struct Delivery {
    pub event: UsageEvent,
    pub claim: String,
    pub payload: Option<Value>,
}

#[async_trait::async_trait]
pub trait BillingStore: Send + Sync + 'static {
    type Error: std::fmt::Display + Send;

    async fn claim_usage_delivery(&self, now: i64) -> Result<Option<Delivery>, Self::Error>;
    async fn freeze_usage_delivery(
        &self,
        delivery: &Delivery,
        payload: &Value,
        now: i64,
    ) -> Result<(), Self::Error>;
    async fn renew_usage_delivery(&self, delivery: &Delivery, now: i64) -> Result<(), Self::Error>;
    async fn begin_usage_delivery(&self, delivery: &Delivery, now: i64) -> Result<(), Self::Error>;
    async fn finish_usage_delivery(
        &self,
        delivery: &Delivery,
        now: i64,
        error: Option<&'static str>,
    ) -> Result<(), Self::Error>;
}

pub struct BillingExporter<Store> {
    store: Arc<Store>,
    config: BillingProviderConfig,
    http: reqwest::Client,
}

impl<Store: BillingStore> BillingExporter<Store> {
    // formal: blocked — Reqwest constructs the existing client using the proved no-follow redirect policy. | billing_exporter_boundary::billing_exporter_freezes_and_verifies_before_beginning_the_post
    pub fn new(store: Arc<Store>, config: BillingProviderConfig) -> Result<Self, String> {
        let http = cma_kit_http::outgoing::no_redirect_client()
            .timeout(Duration::from_secs(20))
            .user_agent("CMA-Sandbox-Usage/1")
            .build()
            .map_err(|_| "could not initialize usage billing transport".to_string())?;
        Ok(Self {
            store,
            config,
            http,
        })
    }
    // formal: blocked — Tokio provides the original 15-second tick and shutdown watch around the billing claim plan. | billing_exporter_boundary::billing_exporter_freezes_and_verifies_before_beginning_the_post
    pub fn spawn(
        self,
        mut stop: tokio::sync::watch::Receiver<bool>,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut ticks = tokio::time::interval(Duration::from_secs(15));
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = stop.changed() => break,
                    _ = ticks.tick() => {
                        // Cancellation leaves an expiring claim and the frozen request.
                        tokio::select! {
                            _ = stop.changed() => break,
                            _ = self.sweep() => {}
                        }
                    }
                }
            }
        })
    }
    // formal: core — Keep the original thirty-claim cap, actual driver result, and finish-after-delivery order. | billing_provider_gate::billing_claim
    pub async fn sweep(&self) {
        for _ in 0..30 {
            let delivery = match billing_claim(self.store.claim_usage_delivery(now()).await) {
                BillingClaim::Deliver(delivery) => delivery,
                BillingClaim::Empty => break,
                BillingClaim::ReportError(error) => {
                    tracing::error!(%error, "usage billing claim failed");
                    break;
                }
            };
            let result = self.deliver(&delivery).await;
            if let Err(error) = &result {
                tracing::warn!(transaction_id = %delivery.event.transaction_id(), error, "usage billing delivery deferred");
            }
            if let Err(error) = self
                .store
                .finish_usage_delivery(&delivery, now(), result.err())
                .await
            {
                tracing::error!(%error, "usage billing acknowledgement failed; stable provider IDs will be retried");
            }
        }
    }
    // formal: core — Call the existing monotonic guard with the same wall clock and renewal interval. | billing_lease_rules::billing_claim_loss
    pub async fn deliver(&self, delivery: &Delivery) -> Result<(), &'static str> {
        self.deliver_guarded(delivery, RENEW_INTERVAL).await
    }

    // formal: core — Give the same guarded lease the original wall time and renewal interval. | billing_lease_rules::billing_claim_loss
    pub async fn deliver_guarded(
        &self,
        delivery: &Delivery,
        interval: Duration,
    ) -> Result<(), &'static str> {
        billing_lease::deliver_guarded(self, delivery, now(), interval).await
    }

    // formal: core — Select reuse or freeze of the actual retained payload before checking owner and target. | billing_provider_gate::billing_frozen_batch
    async fn deliver_claimed(
        &self,
        delivery: &Delivery,
        clock: &Clock,
        post_started: &AtomicBool,
    ) -> Result<(), &'static str> {
        let retained = delivery
            .payload
            .as_ref()
            .map(|payload| serde_json::from_value::<FrozenBatch>(payload.clone()));
        let batch = match billing_frozen_batch(retained) {
            FrozenBillingPlan::Reuse(batch) => batch,
            FrozenBillingPlan::Invalid => return Err("invalid_frozen_payload"),
            FrozenBillingPlan::Freeze => {
                let batch = billing_payload::freeze(
                    &delivery.event,
                    self.config.api_url.as_str(),
                    &self.config.plan_code,
                )?;
                self.store
                    .freeze_usage_delivery(delivery, &json!(batch), clock.now())
                    .await
                    .map_err(|_| "freeze_failed")?;
                batch
            }
        };
        match billing_batch_plan(
            batch.version,
            &batch.api_url,
            self.config.api_url.as_str(),
            &batch.owner,
            delivery.event.owner.as_str(),
            batch.events.len(),
        ) {
            BatchPlan::TargetChanged => return Err("provider_target_changed"),
            BatchPlan::OwnerMismatch => return Err("provider_owner_mismatch"),
            BatchPlan::NoEvents => return Ok(()),
            BatchPlan::VerifyProvider => {}
        }
        self.verify_subscription(&batch).await?;
        // Verification may take several HTTP round trips. Re-establish the exact
        // claim immediately before sending the immutable idempotent request.
        self.store
            .begin_usage_delivery(delivery, clock.now())
            .await
            .map_err(|_| "billing_claim_lost")?;
        post_started.store(true, Ordering::Relaxed);
        let response = self
            .request(reqwest::Method::POST, &["events", "batch"])?
            .json(&json!({ "events": batch.events }))
            .send()
            .await
            .map_err(|_| "provider_outcome_unknown")?;
        match billing_post_reply(response.status().as_u16()) {
            PostReply::Acknowledged => Ok(()),
            PostReply::OutcomeUnknown => Err("provider_outcome_unknown"),
            PostReply::Rejected => Err("provider_rejected_events"),
        }
    }

    // formal: blocked — Reqwest joins the original path segments on the provider URL and borrows the existing zeroizing API key. | billing_exporter_boundary::billing_exporter_freezes_and_verifies_before_beginning_the_post
    fn request(
        &self,
        method: reqwest::Method,
        path: &[&str],
    ) -> Result<reqwest::RequestBuilder, &'static str> {
        let mut url = self.config.api_url.clone();
        url.path_segments_mut()
            .map_err(|_| "invalid_provider_path")?
            .pop_if_empty()
            .extend(path);
        Ok(self
            .http
            .request(method, url)
            .bearer_auth(self.config.api_key.as_str())
            .header(reqwest::header::ACCEPT, "application/json"))
    }
    // formal: core — Use the actual HTTP status and accumulated response size before decoding JSON. | billing_provider_gate::billing_reply_bytes
    async fn read(&self, path: &[&str]) -> Result<Value, &'static str> {
        let mut response = self
            .request(reqwest::Method::GET, path)?
            .send()
            .await
            .map_err(|_| "provider_transport")?;
        if !matches!(
            billing_post_reply(response.status().as_u16()),
            PostReply::Acknowledged
        ) {
            return Err("provider_read_rejected");
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| "provider_transport")? {
            if !billing_reply_bytes(bytes.len(), chunk.len()) {
                return Err("provider_response_too_large");
            }
            bytes.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&bytes).map_err(|_| "invalid_provider_response")
    }
    // formal: core — Apply the subscription, customer, metric and effective plan rules to actual provider replies in read order. | billing_provider_gate::billing_subscription
    async fn verify_subscription(&self, batch: &FrozenBatch) -> Result<(), &'static str> {
        let value = self
            .read(&["subscriptions", &batch.external_subscription_id])
            .await?;
        let subscription = &value["subscription"];
        if !billing_subscription(
            &Subscription {
                id: subscription["external_id"].as_str(),
                owner: subscription["external_customer_id"].as_str(),
                plan: subscription["plan_code"].as_str(),
                status: subscription["status"].as_str(),
                timing: subscription["billing_time"].as_str(),
            },
            &batch.external_subscription_id,
            &batch.owner,
            &batch.plan_code,
        ) {
            return Err("subscription_identity_or_status_mismatch");
        }
        let customer = self.read(&["customers", &batch.owner]).await?;
        if !billing_customer(
            customer["customer"]["external_id"].as_str(),
            customer["customer"]["timezone"].as_str(),
            &batch.owner,
        ) {
            return Err("customer_identity_or_timezone_mismatch");
        }
        // Verify this subscription's effective plan, including its overrides.
        let charges = subscription["plan"]["charges"]
            .as_array()
            .ok_or("missing_plan_charges")?;
        let charges: Vec<_> = charges
            .iter()
            .map(|charge| PlanCharge {
                nested_code: charge["billable_metric"]["code"].as_str(),
                direct_code: charge["billable_metric_code"].as_str(),
                model: charge["charge_model"].as_str(),
            })
            .collect();
        for code in billing_payload::METRICS {
            let definition = self.read(&["billable_metrics", code]).await?;
            let metric = &definition["billable_metric"];
            if !billing_metric_definition(
                metric["code"].as_str(),
                metric["aggregation_type"].as_str(),
                metric["field_name"].as_str(),
                code,
            ) {
                return Err("sandbox_metric_definition_mismatch");
            }
            if !billing_standard_charge(&charges, code) {
                return Err("missing_sandbox_plan_charge");
            }
        }
        Ok(())
    }
}

// formal: blocked — Read the original wall clock and preserve epoch failure as zero. | billing_exporter_boundary::billing_exporter_freezes_and_verifies_before_beginning_the_post
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

#[async_trait::async_trait]
impl<Store: BillingStore> BillingLease for BillingExporter<Store> {
    type Delivery = Delivery;

    // formal: core — Map renewal failure to the exact before-POST lease loss. | billing_lease_rules::billing_claim_loss
    async fn renew(&self, delivery: &Delivery, now: i64) -> Result<(), &'static str> {
        self.store
            .renew_usage_delivery(delivery, now)
            .await
            .map_err(|_| crate::billing_lease_rules::billing_claim_loss(false))
    }

    // formal: core — Use the original frozen-batch path with the same guarded attempt clock and POST flag. | billing_provider_gate::billing_frozen_batch
    async fn deliver_claimed(
        &self,
        delivery: &Delivery,
        clock: &Clock,
        post_started: &AtomicBool,
    ) -> Result<(), &'static str> {
        BillingExporter::deliver_claimed(self, delivery, clock, post_started).await
    }
}

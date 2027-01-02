//! Operator-scoped warming with the original live canary authorization.
use std::{future::Future, time::Duration};

use mongodb::bson::doc;
use serde::Deserialize;

use crate::{
    report_warmer_rules::{warm_schedule, warm_scope_plan, warm_success, WarmSchedule},
    sandbox_metrics::{Result, Scope, ViewInput, ViewSelection, ViewWindow},
    unavailable, ReportingStore, CONTROL,
};

const TRACE_TARGET: &str = "cma::sandbox_metrics::warmer";

/// Existing configurations keep warming 24 hours; other windows are explicit.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WarmSelection {
    pub principal: String,
    pub admin: bool,
    pub sandbox_id: Option<String>,
    #[serde(default)]
    pub window: ViewWindow,
}

impl WarmSelection {
    // formal: no decision — Project the original configured principal and admin flag.
    pub fn scope(&self) -> Scope {
        Scope {
            principal: self.principal.clone(),
            admin: self.admin,
        }
    }
}

pub struct WarmPolicy<'a> {
    pub enabled: bool,
    pub warm_enabled: bool,
    pub warm_seconds: u64,
    pub scopes: &'a [WarmSelection],
}

pub trait WarmPorts: Sync {
    fn now(&self) -> u64;
    fn check_circuit(&self, at: u64) -> Result<()>;
    fn authorize<'a>(
        &'a self,
        scope: &'a Scope,
        sandbox_id: &'a str,
    ) -> impl Future<Output = Result<()>> + Send + 'a;
    fn latest_view<'a>(
        &'a self,
        scope: &'a Scope,
        selection: &'a ViewSelection,
        at: u64,
    ) -> impl Future<Output = Result<()>> + Send + 'a;
}

// formal: core — Keep the proved activation, tick, timeout and lease settings around the original Tokio loop. | report_warmer_rules::warm_schedule
pub async fn warm_views(store: &ReportingStore, ports: &impl WarmPorts, policy: WarmPolicy<'_>) {
    let Some(plan) = warm_schedule(policy.enabled, policy.warm_enabled, policy.warm_seconds) else {
        return;
    };
    let mut ticks = tokio::time::interval(Duration::from_secs(plan.interval_seconds));
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        ticks.tick().await;
        let holder = format!("{}{}", plan.holder_prefix, uuid::Uuid::new_v4().simple());
        let result = tokio::time::timeout(
            Duration::from_secs(plan.deadline_seconds),
            schedule_round(store, ports, policy.scopes, &plan, &holder),
        )
        .await;
        tracing::info!(target: TRACE_TARGET, success = warm_success(result), scopes = policy.scopes.len(),
            "usage report warmer scheduled");
        let _ = store.release(plan.key, &holder).await;
    }
}

// formal: core — Apply the same activation plan to one test round and preserve the existing release result. | report_warmer_rules::warm_schedule
pub async fn warm_once(
    store: &ReportingStore,
    ports: &impl WarmPorts,
    policy: WarmPolicy<'_>,
    holder: &str,
) -> Result<()> {
    let Some(plan) = warm_schedule(policy.enabled, policy.warm_enabled, policy.warm_seconds) else {
        return Ok(());
    };
    let result = schedule_round(store, ports, policy.scopes, &plan, holder).await;
    store.release(plan.key, holder).await?;
    result
}

// formal: core — Check each configured canary under its exact non-admin scope before invoking the application view callback. | report_warmer_rules::warm_scope_plan
async fn schedule_round(
    store: &ReportingStore,
    ports: &impl WarmPorts,
    scopes: &[WarmSelection],
    schedule: &WarmSchedule,
    holder: &str,
) -> Result<()> {
    ports.check_circuit(ports.now())?;
    store
        .collection(CONTROL)
        .update_one(
            doc! {"_id": schedule.key},
            doc! {"$setOnInsert": {"document_schema_version": schedule.schema_version,
            "lease_until": schedule.initial_expiry, "holder": schedule.initial_holder}},
        )
        .upsert(true)
        .await
        .map_err(unavailable)?;
    if !store
        .lease(schedule.key, holder, schedule.lease_seconds)
        .await?
    {
        return Ok(());
    }
    for registered in scopes {
        let at = ports.now();
        let plan = warm_scope_plan(
            &registered.principal,
            registered.admin,
            registered.sandbox_id.as_deref(),
        );
        let mut input = ViewInput {
            window: registered.window,
            ..ViewInput::default()
        };
        input.filters.sandbox_id = plan.requested_id.map(str::to_owned);
        let selection = input.validate(at)?;
        let scope = Scope {
            principal: plan.principal.to_owned(),
            admin: plan.admin,
        };
        if let Some(canary) = plan.canary {
            let owner = Scope {
                principal: canary.principal.to_owned(),
                admin: canary.admin,
            };
            ports.authorize(&owner, canary.sandbox_id).await?;
        }
        ports.latest_view(&scope, &selection, at).await?;
    }
    Ok(())
}

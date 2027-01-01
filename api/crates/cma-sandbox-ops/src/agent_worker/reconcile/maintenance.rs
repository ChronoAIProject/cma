//! Rate-limit optional maintenance discovery, never connection recovery or writes.
use std::{collections::HashMap, future::Future, sync::Mutex, time::Duration};

use layer2_core::{sandbox::store::AgentConnectionRecoveryCandidate, AgentId};
use tokio::time::Instant;

use crate::agent_worker::connection_maintenance_rules::{
    connection_maintenance, maintenance_migration_refund, maintenance_runtime,
    ConnectionMaintenance, MaintenanceRuntime,
};
use crate::rules::skip_unchanged_maintenance;

use super::sweep::ReconcileCounts;

const RETRY_INTERVAL: Duration = Duration::from_secs(30);
const MAX_TRACKED: usize = 1024;

struct Observation {
    candidate: AgentConnectionRecoveryCandidate,
    desired_revision: u64,
    retry_at: Instant,
}

#[derive(Default)]
pub struct MaintenanceChecks(Mutex<HashMap<AgentId, Observation>>);

impl MaintenanceChecks {
    // formal: core — Mutex/HashMap and Tokio Instant govern advisory cache retention; compare the complete observed candidate through the core | rules::skip_unchanged_maintenance
    pub fn should_check(
        &self,
        candidate: &AgentConnectionRecoveryCandidate,
        desired_revision: u64,
    ) -> bool {
        let now = Instant::now();
        let mut entries = self.0.lock().unwrap_or_else(|error| error.into_inner());
        let unchanged = match entries.get(&candidate.agent_id) {
            Some(entry) => skip_unchanged_maintenance(
                entry.candidate == *candidate,
                entry.desired_revision,
                desired_revision,
                now < entry.retry_at,
            ),
            None => false,
        };
        if unchanged {
            return false;
        }
        if entries.len() >= MAX_TRACKED {
            entries.retain(|_, entry| now < entry.retry_at);
        }
        // Saturation fails open: tracking is only an optimization. No result
        // here grants authority, and mutable parent/runtime state is rechecked
        // at least every 30 seconds even when the Agent itself has not changed.
        if entries.len() < MAX_TRACKED || entries.contains_key(&candidate.agent_id) {
            entries.insert(
                candidate.agent_id.clone(),
                Observation {
                    candidate: candidate.clone(),
                    desired_revision,
                    retry_at: now + RETRY_INTERVAL,
                },
            );
        }
        true
    }
}

const MANAGED_GUIDANCE_REVISION: u64 = 1;

// formal: blocked — Retain the original registry observation, read a positive readiness hint only when needed, and keep the throttle after the hint. | runtime and refresh futures, throttle clock, tracing | connection_maintenance, maintenance_runtime, maintenance_migration_refund | retained_connection::connection_maintenance_reads_runtime_before_throttle
pub async fn maintain_attached_connection<'a, Resolve, Input, Ready, Refresh, Error>(
    candidate: &AgentConnectionRecoveryCandidate,
    migration: Option<(u64, &'a str)>,
    counts: &mut ReconcileCounts,
    resolve: impl FnOnce() -> Resolve,
    readiness: impl FnOnce(Input) -> Ready,
    throttle: impl FnOnce(&AgentConnectionRecoveryCandidate, u64) -> bool,
    refresh: impl FnOnce(u64, Option<&'a str>) -> Refresh,
) where
    Resolve: Future<Output = Option<Input>>,
    Ready: Future<Output = bool>,
    Refresh: Future<Output = Result<bool, Error>>,
    Error: std::fmt::Display,
{
    let (desired, origin) = match connection_maintenance(
        candidate.managed_guidance_revision,
        candidate.managed_context_eligible,
        MANAGED_GUIDANCE_REVISION,
        migration,
        counts.transport_attempts,
    ) {
        ConnectionMaintenance::Current => {
            counts.context_current += 1;
            return;
        }
        ConnectionMaintenance::Deferred => {
            counts.context_deferred += 1;
            return;
        }
        ConnectionMaintenance::Fresh { desired, origin } => (desired, origin),
    };
    let connection = resolve().await;
    let migration = origin.is_some();
    if let MaintenanceRuntime::ReadReadiness =
        maintenance_runtime(migration, connection.is_some(), None)
    {
        let ready = readiness(connection.expect("a retained connection was resolved")).await;
        if let MaintenanceRuntime::Defer = maintenance_runtime(migration, true, Some(ready)) {
            counts.context_runtime_deferred += 1;
            return;
        }
    }
    if !throttle(candidate, desired) {
        counts.context_throttled += 1;
        return;
    }
    counts.context_checks += 1;
    // Retain the charge when cancellation leaves the outcome uncertain.
    if migration {
        counts.transport_attempts += 1;
    }
    let result = refresh(desired, origin).await;
    if maintenance_migration_refund(migration, result.as_ref().ok().copied()) {
        counts.transport_attempts -= 1;
    }
    if let Err(error) = result {
        tracing::debug!(agent_id = %candidate.agent_id, %error, "managed context refresh deferred");
    }
}

#[cfg(test)]
mod tests;

//! Connect Usage STOP polling to the process-local hint cache and CMA codecs.

use std::time::Instant;

#[cfg(test)]
use std::time::Duration;

use cma_usage::budget_stop_source::{
    seed_platform_enabled_hint, BudgetStopReadCodec, BudgetStopReadStore, BudgetStopSettings,
};
use cma_usage::budget_stop_source_rules::{
    budget_stop_agent_fields, budget_stop_settings_fields, platform_stop_cache_age,
    platform_stop_cache_entry, platform_stop_cache_key, platform_stop_hint, platform_stop_noted,
    PlatformStopCacheEntry,
};
use layer2_core::budget::{BudgetError, BudgetStop, SpendSource};
use layer2_core::sandbox::store::AgentStore;
use layer2_core::{AgentId, SubjectId};
use mongodb::bson::Document;

use super::period::{period_key, snapshot};
use super::{decode, owner_budget_key, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION};

#[derive(Default)]
pub(in crate::store) struct PlatformStopCache {
    enabled: Option<bool>,
    stop: Option<PlatformStopCacheEntry<Instant>>,
}

#[cfg(test)]
#[path = "source_tests.rs"]
mod tests;

impl MongoSandboxStore {
    // formal: blocked — std::sync::Mutex supplies the retained optional flag to platform_stop_hint. | stale_stop_cache_cannot_create_a_new_turn_receipt_after_lift
    pub(in crate::store) fn platform_enabled_hint(&self) -> bool {
        platform_stop_hint(
            self.platform
                .stop_cache
                .lock()
                .ok()
                .and_then(|cache| cache.enabled),
        )
    }

    // formal: blocked — std::sync::Mutex retains the original policy presence through platform_stop_noted. | stale_stop_cache_cannot_create_a_new_turn_receipt_after_lift
    pub(super) fn note_platform_enabled(&self, enabled: bool) {
        if let Ok(mut cache) = self.platform.stop_cache.lock() {
            cache.enabled = platform_stop_noted(enabled);
        }
    }

    // formal: blocked — MongoDB Collection and the BSON decoder supply the original settings result to platform_stop_seed. | stale_stop_cache_cannot_create_a_new_turn_receipt_after_lift
    pub(in crate::store) async fn seed_platform_enabled_hint(&self) {
        seed_platform_enabled_hint(
            &self.budget_settings,
            |enabled| self.note_platform_enabled(enabled),
            decode_stop_settings,
        )
        .await;
    }

    // formal: blocked — std::sync::Mutex and Instant supply the cached period and elapsed time to platform_stop_cache_key and platform_stop_cache_age. | stale_stop_cache_cannot_create_a_new_turn_receipt_after_lift
    fn cached_stop(&self, key: &str) -> Option<bool> {
        let cache = self.platform.stop_cache.lock().ok()?;
        let read = platform_stop_cache_key(
            cache
                .stop
                .as_ref()
                .map(|read| (read.period_key.as_str(), read)),
            key,
        )?;
        platform_stop_cache_age(read.read_at.elapsed().as_secs(), read.closed)
    }

    // formal: blocked — std::sync::Mutex and Instant store the original key, result and read time through platform_stop_cache_entry. | stale_stop_cache_cannot_create_a_new_turn_receipt_after_lift
    fn remember_platform_stop(&self, key: String, closed: bool) {
        if let Ok(mut cache) = self.platform.stop_cache.lock() {
            cache.stop = Some(platform_stop_cache_entry(key, closed, Instant::now()));
        }
    }

    #[cfg(test)]
    pub(in crate::store) fn age_platform_stop_cache(&self, by: Duration) {
        if let Ok(mut cache) = self.platform.stop_cache.lock() {
            if let Some(read) = cache.stop.as_mut() {
                read.read_at = read.read_at.checked_sub(by).unwrap_or(read.read_at);
            }
        }
    }
}

// formal: blocked — MongoDB BSON Document supplies the decoded platform and owner fields to budget_stop_settings_fields. | platform_stop_authority_conflicts_with_a_lift_or_disable_after_its_snapshot
fn decode_stop_settings(
    document: &Document,
    owner: Option<&SubjectId>,
) -> Result<BudgetStopSettings, BudgetError> {
    snapshot(document, owner)
        .map(|settings| budget_stop_settings_fields(settings.platform, settings.owner))
}

#[async_trait::async_trait]
impl SpendSource for MongoSandboxStore {
    // formal: blocked — The SpendSource and AgentStore async traits supply the loaded Agent and guarded STOP callback to the Usage budget_stop_active_turn path. | stale_stop_cache_cannot_create_a_new_turn_receipt_after_lift
    async fn stop_requested(
        &self,
        agent_id: &AgentId,
        runtime_generation: u64,
        now_seconds: u64,
    ) -> Result<Option<BudgetStop>, BudgetError> {
        BudgetStopReadStore {
            settings: &self.budget_settings,
            rows: &self.model_budget,
            schema_version: DOCUMENT_SCHEMA_VERSION,
            note_enabled: |enabled| self.note_platform_enabled(enabled),
            cached_stop: |key: &str| self.cached_stop(key),
            remember_stop: |key, closed| self.remember_platform_stop(key, closed),
        }
        .stop_requested(
            BudgetStopReadCodec {
                decode_settings: decode_stop_settings,
                decode_period: decode,
                decode_reason: decode,
                decode_turn: decode,
                decode_owner: decode,
                period_key,
                owner_key: owner_budget_key,
            },
            runtime_generation,
            now_seconds,
            async {
                self.get_agent(agent_id)
                    .await
                    .map_err(|_| BudgetError::Unavailable)
                    .map(|agent| {
                        agent.map(|agent| {
                            budget_stop_agent_fields(
                                agent.id,
                                agent.owner,
                                agent.conversation.runtime_generation,
                                agent.conversation.active_turn,
                            )
                        })
                    })
            },
            async |key: &str| self.record_platform_stop(key).await,
        )
        .await
    }
}

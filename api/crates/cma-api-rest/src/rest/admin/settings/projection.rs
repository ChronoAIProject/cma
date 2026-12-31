use std::collections::BTreeMap;

use layer2_core::{PlatformSettingsService, StoredPlatformSettings};
use serde::Serialize;
use utoipa::ToSchema;

use super::body::PlatformSettingsBody;

/// Admission limits of this Agent Manager, independent of current use.
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct CapacitySplit {
    ordinary: usize,
    reserved: usize,
}

// Public RuntimeLimits can bypass the startup validator. Preserve the original
// subtraction's overflow behavior for those inputs.
fn ordinary_slots(limit: usize, reserved: usize) -> usize {
    match crate::capacity_split(limit, reserved) {
        Some((ordinary, _)) => ordinary,
        None => limit - reserved,
    }
}

impl CapacitySplit {
    fn new(limit: usize, reserved: usize) -> Self {
        Self {
            ordinary: ordinary_slots(limit, reserved),
            reserved,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct RuntimeCapacityView {
    /// Conversation and desktop streams share these slots.
    streams: CapacitySplit,
    requests: CapacitySplit,
    /// A stricter reservation on the same request slots when applicable.
    #[serde(skip_serializing_if = "Option::is_none")]
    unpooled_requests: Option<CapacitySplit>,
    connections: CapacitySplit,
}

impl From<layer2_core::platform_service::RuntimeLimits> for RuntimeCapacityView {
    fn from(limits: layer2_core::platform_service::RuntimeLimits) -> Self {
        Self {
            streams: CapacitySplit::new(limits.streams, limits.stream_reserve),
            requests: CapacitySplit::new(limits.requests, limits.request_reserve),
            unpooled_requests: crate::unpooled_reserve(
                limits.request_reserve,
                limits.unpooled_request_reserve,
            )
            .map(|reserve| CapacitySplit::new(limits.requests, reserve)),
            connections: CapacitySplit::new(limits.connections, limits.connection_reserve),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct SettingChangeView {
    actor_reference: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    actor_name: Option<String>,
    at: String,
    revision: u64,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct SettingsView {
    revision: u64,
    settings: PlatformSettingsBody,
    concurrency_defaults: super::ConcurrencyBody,
    #[serde(skip_serializing_if = "Option::is_none")]
    runtime_capacity: Option<RuntimeCapacityView>,
    model_budget_writes_available: bool,
    model_request_budget_writes_available: bool,
    platform_spend_writes_available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    owner_day_timezones: Option<&'static [String]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    setting_changes: Option<BTreeMap<String, SettingChangeView>>,
}

impl SettingsView {
    // formal: core — Expose settings attribution only with authorized audit visibility. | admin_access_rules::audit_visible
    pub(super) fn new(
        value: StoredPlatformSettings,
        service: &PlatformSettingsService,
        allowed: bool,
        names: &BTreeMap<String, String>,
    ) -> Self {
        Self {
            revision: value.revision,
            settings: value.settings.into(),
            runtime_capacity: service.runtime_limits().map(Into::into),
            concurrency_defaults: super::ConcurrencyBody {
                ordinary_relay_requests: Some(service.ordinary_relay_default()),
                file_preview_concurrency: Some(
                    layer2_core::platform::DEFAULT_FILE_PREVIEW_CONCURRENCY,
                ),
                agent_open_concurrency: service.runtime_limits().map(|limits| {
                    Some(layer2_core::platform::agent_open_limit(
                        ordinary_slots(limits.connections, limits.connection_reserve),
                        ordinary_slots(limits.requests, limits.unpooled_request_reserve),
                    ))
                }),
            },
            model_budget_writes_available: service.model_budget_writes_enabled(),
            model_request_budget_writes_available: service.model_request_budget_writes_enabled(),
            platform_spend_writes_available: service.platform_spend_writes_enabled(),
            owner_day_timezones: service.owner_day_timezones(),
            setting_changes: crate::admin_access_rules::audit_visible(allowed, value.changes).map(
                |changes| {
                    changes
                        .into_iter()
                        .map(|(key, change)| {
                            (
                                key,
                                SettingChangeView {
                                    actor_reference: super::super::activity::actor_reference(
                                        &change.actor.0,
                                    ),
                                    actor_name: names.get(&change.actor.0).cloned(),
                                    at: change.at,
                                    revision: change.revision,
                                },
                            )
                        })
                        .collect()
                },
            ),
        }
    }
}

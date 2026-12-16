use layer2_core::platform::ConcurrencySettings;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConcurrencyBody {
    /// Concurrent ordinary relay requests per Agent Manager. Null inherits its startup limit.
    #[serde(deserialize_with = "Option::deserialize")]
    #[schema(required = true, minimum = 1, maximum = 4096)]
    pub(super) ordinary_relay_requests: Option<u16>,
    /// Concurrent file previews of up to 1 MiB per Agent Manager.
    #[serde(deserialize_with = "Option::deserialize")]
    #[schema(required = true, minimum = 1, maximum = 8)]
    pub(super) file_preview_concurrency: Option<u16>,
    /// Concurrent Agent opens per Agent Manager, clamped to local native headroom.
    /// Omit to retain the current value. Null restores the startup limit.
    #[serde(
        default,
        deserialize_with = "super::budget::present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(required = false, value_type = Option<u16>, minimum = 1, maximum = 41)]
    pub(super) agent_open_concurrency: Option<Option<u16>>,
}

impl From<ConcurrencyBody> for ConcurrencySettings {
    fn from(body: ConcurrencyBody) -> Self {
        Self {
            ordinary_relay_requests: body.ordinary_relay_requests,
            file_preview_concurrency: body.file_preview_concurrency,
            agent_open_concurrency: body.agent_open_concurrency.flatten(),
        }
    }
}

impl From<ConcurrencySettings> for ConcurrencyBody {
    fn from(settings: ConcurrencySettings) -> Self {
        Self {
            ordinary_relay_requests: settings.ordinary_relay_requests,
            file_preview_concurrency: settings.file_preview_concurrency,
            agent_open_concurrency: Some(settings.agent_open_concurrency),
        }
    }
}

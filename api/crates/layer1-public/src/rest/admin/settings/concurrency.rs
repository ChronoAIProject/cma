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
    /// Concurrent file previews of up to 1024 bytes per Agent Manager.
    #[serde(deserialize_with = "Option::deserialize")]
    #[schema(required = true, minimum = 1, maximum = 8)]
    pub(super) file_preview_concurrency: Option<u16>,
}

impl From<ConcurrencyBody> for ConcurrencySettings {
    fn from(body: ConcurrencyBody) -> Self {
        Self {
            ordinary_relay_requests: body.ordinary_relay_requests,
            file_preview_concurrency: body.file_preview_concurrency,
        }
    }
}

impl From<ConcurrencySettings> for ConcurrencyBody {
    fn from(settings: ConcurrencySettings) -> Self {
        Self {
            ordinary_relay_requests: settings.ordinary_relay_requests,
            file_preview_concurrency: settings.file_preview_concurrency,
        }
    }
}

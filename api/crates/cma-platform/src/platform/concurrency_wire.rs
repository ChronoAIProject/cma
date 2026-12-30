//! Stored shape for the separately retained concurrency limits.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::ConcurrencySettings;

#[derive(Serialize, Deserialize)]
#[serde(rename = "ConcurrencySettings", deny_unknown_fields)]
struct ConcurrencySettingsWire {
    ordinary_relay_requests: Option<u16>,
    file_preview_concurrency: Option<u16>,
}

impl Serialize for ConcurrencySettings {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        ConcurrencySettingsWire {
            ordinary_relay_requests: self.ordinary_relay_requests,
            file_preview_concurrency: self.file_preview_concurrency,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ConcurrencySettings {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = ConcurrencySettingsWire::deserialize(deserializer)?;
        Ok(Self {
            ordinary_relay_requests: wire.ordinary_relay_requests,
            file_preview_concurrency: wire.file_preview_concurrency,
            agent_open_concurrency: None,
        })
    }
}

use serde::{Deserialize, Serialize};
mod validation;

#[cfg(verus_keep_ghost)]
include!("browser_validation_exports_spec.rs");

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserOperation {
    Status,
    Enable,
    Disable,
    Observe,
    Release,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrowserRequest {
    pub sandbox_id: String,
    pub runtime_generation: u64,
    pub boot_id: String,
    pub agent_id: crate::AgentSlot,
    pub operation: BrowserOperation,
    #[serde(default)]
    pub observer: Option<String>,
    #[serde(default)]
    pub context_id: Option<String>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum BrowserState {
    NotEnabled,
    Unsupported,
    Loading,
    Ready,
    Live,
    Paused,
    Disconnected,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
pub struct BrowserFrame {
    pub sequence: u64,
    pub captured_at: String,
    pub media_type: String,
    pub width: u32,
    pub height: u32,
    pub data: String,
}

impl std::fmt::Debug for BrowserFrame {
    // formal: blocked — Render only the frame sequence and encoded length. | formatting | std::fmt owns debug-struct formatting and writes. | browser_command::browser_diagnostics_do_not_expose_payloads
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("BrowserFrame")
            .field("sequence", &self.sequence)
            .field("encoded_bytes", &self.data.len())
            .finish_non_exhaustive()
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
pub struct BrowserObservation {
    /// Sanitized current origin; no path, query, fragment or credentials.
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub address: Option<String>,
    pub state: BrowserState,
    pub context_id: Option<String>,
    pub location: String,
    pub frame: Option<BrowserFrame>,
    pub observers: u32,
    pub captures: u64,
    pub bytes: u64,
    pub min_interval_ms: u32,
    pub fresh_for_ms: u32,
    pub max_frame_bytes: u32,
    pub max_observers: u32,
}

impl BrowserObservation {
    // Rule — Keep the supplied state and start with a blank page, no context or frame, zero activity, and fixed idle limits.
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_idle_rule(state, &result)))]
    pub fn idle(state: BrowserState) -> Self {
        Self {
            state,
            address: None,
            context_id: None,
            location: "Blank page".to_owned(),
            frame: None,
            observers: 0,
            captures: 0,
            bytes: 0,
            min_interval_ms: 1000,
            fresh_for_ms: 3000,
            max_frame_bytes: 262144,
            max_observers: 16,
        }
    }

    // formal: core — Require the address, display limits, state and optional frame to agree. | URL, UUID and base64 boundary | The checked value rules receive the unchanged observation, URL parts and decoded frame bytes. | browser::validation::observation_fields_valid
    pub fn valid(&self) -> bool {
        use base64::Engine as _;
        self.address
            .as_ref()
            .is_none_or(|value| match validation::address_check(value) {
                validation::AddressCheck::Blank => true,
                validation::AddressCheck::Refuse => false,
                validation::AddressCheck::Parse => url::Url::parse(value).is_ok_and(|url| {
                    validation::origin_matches(
                        url.scheme(),
                        &url.origin().ascii_serialization(),
                        value,
                    )
                }),
            })
            && validation::observation_fields_valid(self)
            && self
                .context_id
                .as_ref()
                .is_none_or(|value| uuid::Uuid::parse_str(value).is_ok())
            && self.frame.as_ref().is_none_or(|frame| {
                validation::frame_metadata_valid(frame)
                    && base64::engine::general_purpose::STANDARD
                        .decode(&frame.data)
                        .is_ok_and(|bytes| validation::jpeg_frame_bytes_valid(&bytes))
            })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
pub struct BrowserReceipt {
    pub agent_id: crate::AgentSlot,
    pub boot_id: String,
    pub observation: BrowserObservation,
}
#[cfg(test)]
mod observation_tests {
    use super::*;

    #[test]
    fn accepts_old_observations_and_only_sanitized_optional_addresses() {
        let idle = BrowserObservation::idle(BrowserState::Ready);
        let encoded = serde_json::to_value(&idle).unwrap();
        assert!(encoded.get("address").is_none());
        let mut decoded: BrowserObservation = serde_json::from_value(encoded).unwrap();
        assert!(decoded.valid());
        for address in [
            "about:blank",
            "http://localhost:5173",
            "https://example.com",
        ] {
            decoded.address = Some(address.into());
            assert!(decoded.valid(), "{address}");
        }
        for address in [
            "https://example.com/secret",
            "https://example.com?query=private",
            "https://example.com#private",
            "https://user:pass@example.com",
            "file:///home/private",
            "javascript:alert(1)",
        ] {
            decoded.address = Some(address.into());
            assert!(!decoded.valid(), "{address}");
        }
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for BrowserState { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for BrowserState { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for BrowserFrame { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for BrowserFrame { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for BrowserObservation { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for BrowserObservation { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for BrowserReceipt { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for BrowserReceipt { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }

//! Encode and read the original native pool definition annotation.

use serde::{de::DeserializeOwned, Deserialize, Serialize};

use super::management_plan_policy::pool_definition_fits;
use super::pod_policy::NativePoolPodPolicy;

#[derive(Serialize, Deserialize)]
#[serde(
    deny_unknown_fields,
    bound(deserialize = "Spec: Deserialize<'de>, Network: Deserialize<'de>")
)]
pub struct NativePoolDefinition<Spec, Network> {
    pub spec: Spec,
    pub pod_policy: NativePoolPodPolicy<Network>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolDefinitionError {
    MissingOrOversized,
    Malformed,
}

// formal: blocked — Write the original pool definition JSON fields in order. | Serde JSON serialization | Preserve the spec and Pod policy names and optional-field encoding. | pool_management_plan::pool_definition_preserves_wire_bytes_and_read_bound
pub fn encode_pool_definition(
    spec: &impl Serialize,
    pod_policy: NativePoolPodPolicy<impl Serialize>,
) -> Result<String, serde_json::Error> {
    serde_json::to_string(&NativePoolDefinition { spec, pod_policy })
}

// formal: blocked — Decode only an original bounded annotation. | Serde JSON deserialization | Apply the byte bound before parsing and distinguish a missing annotation from malformed JSON. | pool_management_plan::pool_definition_preserves_wire_bytes_and_read_bound
pub fn decode_pool_definition<Spec: DeserializeOwned, Network: DeserializeOwned>(
    encoded: Option<&str>,
) -> Result<NativePoolDefinition<Spec, Network>, PoolDefinitionError> {
    let encoded = encoded
        .filter(|value| pool_definition_fits(value.len()))
        .ok_or(PoolDefinitionError::MissingOrOversized)?;
    serde_json::from_str(encoded).map_err(|_| PoolDefinitionError::Malformed)
}

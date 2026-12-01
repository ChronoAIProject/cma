use super::wire;
use crate::{canonical, EncodeError};
use cma_runtime_policy::{RegistryV1, RuntimeSwitchKey, Scope};

pub(super) fn catalog(scope: Scope, keys: &[RuntimeSwitchKey]) -> Result<String, EncodeError> {
    // TODO: Use the published switch registry catalog when it is available.
    canonical::hash(&(
        "cma-effective-config-readback-catalog",
        RegistryV1::VERSION,
        scope,
        RegistryV1::defaults_hash(),
        keys,
    ))
    .map_err(|_| EncodeError::Encoding)
}

pub(super) fn runtime(scope: Scope, values: &[wire::Value]) -> Result<String, EncodeError> {
    let entries: Vec<_> = values
        .iter()
        .map(|entry| (entry.key, entry.value, entry.decision))
        .collect();
    canonical::hash(&("cma-effective-config-readback-runtime", 1, scope, entries))
        .map_err(|_| EncodeError::Encoding)
}

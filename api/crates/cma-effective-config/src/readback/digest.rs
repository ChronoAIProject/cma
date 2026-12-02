use super::wire;
use crate::{canonical, EncodeError};
use cma_runtime_policy::Scope;

pub(super) fn runtime(scope: Scope, values: &[wire::Value]) -> Result<String, EncodeError> {
    let entries: Vec<_> = values
        .iter()
        .map(|entry| (entry.key, entry.value, entry.decision))
        .collect();
    canonical::hash(&("cma-effective-config-readback-runtime", 1, scope, entries))
        .map_err(|_| EncodeError::Encoding)
}

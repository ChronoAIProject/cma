//! Checked versions shared by retained binding BSON codecs.
use crate::rules::binding_version_result;
use cma_kit_mongo::integer::signed_value;
use layer2_core::sandbox::store::SandboxStoreError;

// formal: core — Return the signed BSON version or the binding corruption error. | Layer 2 error boundary | Convert with the Mongo kit and carry the binding refusal into the store error. | rules::binding_version_result
pub fn integer(value: u64) -> Result<i64, SandboxStoreError> {
    binding_version_result(signed_value(value))
        .map_err(|reason| SandboxStoreError::Corrupt(reason.into()))
}

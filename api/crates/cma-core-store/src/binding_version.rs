//! Checked versions shared by retained binding BSON codecs.
use cma_kit_mongo::signed;
use layer2_core::sandbox::store::SandboxStoreError;

pub fn integer(value: u64) -> Result<i64, SandboxStoreError> {
    signed(value, "binding version").map_err(SandboxStoreError::Corrupt)
}

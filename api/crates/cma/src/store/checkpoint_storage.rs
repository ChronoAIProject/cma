//! Preserve the existing store entry points and application test fixtures.
pub(crate) use cma_core_store::checkpoint_storage::{
    checkpoint_object_key, checkpoint_object_key_base,
};
#[cfg(not(test))]
pub(crate) use cma_core_store::checkpoint_storage::{
    CheckpointBlobStore, RetiredCheckpointStorage,
};

#[cfg(test)]
#[path = "checkpoint_storage/fixture_port.rs"]
mod fixture_port;
#[cfg(test)]
pub(crate) use fixture_port::{
    test_storage, CheckpointBlobStore, RetiredCheckpointStorage, UPLOAD_LIFETIME,
};

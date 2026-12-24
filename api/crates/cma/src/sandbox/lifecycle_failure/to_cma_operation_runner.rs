//! Definitions that move to `cma-operation-runner`.

use super::*;

pub(crate) fn discovery_batch_id() -> Option<Uuid> {
    DISCOVERY_BATCH.try_with(|id| *id).ok()
}

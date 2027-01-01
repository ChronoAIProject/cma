//! Supply the retained floor to the existing due-page reader.
use layer2_core::sandbox::store::SandboxStoreError;

use super::super::sandbox_mongo::MongoSandboxStore;
pub(crate) use cma_core_store::turn_timeout_discovery::{index, Candidate, PAGE_SIZE};

// formal: no decision — Read the original migration floor and give the original collection to the moved reader.
pub(crate) async fn page(
    store: &MongoSandboxStore,
    after: Option<&Candidate>,
    now_ms: i64,
) -> Result<Vec<Candidate>, SandboxStoreError> {
    let retained = super::floor::retained(store).await?;
    cma_core_store::turn_timeout_discovery::page(&store.agents, retained, after, now_ms).await
}

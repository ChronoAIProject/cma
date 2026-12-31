//! Query the authoritative obligation with an explicitly installed index.
use futures_util::TryStreamExt;
use layer2_core::sandbox::store::SandboxStoreError;

use super::super::sandbox_mongo::MongoSandboxStore;
use cma_core_store::turn_timeout_discovery::{query, read_candidate};

pub(crate) use cma_core_store::turn_timeout_discovery::{index, Candidate, PAGE_SIZE};

// formal: core — Read the retained floor before issuing the due-page query and decoding the original rows. | cma_core_store::turn_timeout_discovery::query
pub(crate) async fn page(
    store: &MongoSandboxStore,
    after: Option<&Candidate>,
    now_ms: i64,
) -> Result<Vec<Candidate>, SandboxStoreError> {
    let retained = super::floor::retained(store).await?;
    let Some((filter, options)) = query(retained, after, now_ms) else {
        return Ok(Vec::new());
    };
    let rows: Vec<_> = store
        .agents
        .find(filter)
        .with_options(options)
        .await
        .map_err(super::unavailable)?
        .try_collect()
        .await
        .map_err(super::unavailable)?;
    rows.into_iter().map(|row| read_candidate(&row)).collect()
}

//! Query the authoritative obligation with an explicitly installed index.
use futures_util::TryStreamExt;
use layer2_core::sandbox::store::SandboxStoreError;

use mongodb::{bson::Document, Collection};

use super::{query, read_candidate, Candidate};

// formal: core — Skip the due page without the retained floor, or apply the original query and decode its rows. | MongoDB cursor and BSON codec | Apply both existing exact query and projected-candidate rules to the originally supplied floor and collection. Also decided by rules::due_candidate. | turn_timeout_discovery::rules::due_page
pub async fn page(
    agents: &Collection<Document>,
    retained: bool,
    after: Option<&Candidate>,
    now_ms: i64,
) -> Result<Vec<Candidate>, SandboxStoreError> {
    let Some((filter, options)) = query(retained, after, now_ms) else {
        return Ok(Vec::new());
    };
    let rows: Vec<_> = agents
        .find(filter)
        .with_options(options)
        .await
        .map_err(unavailable)?
        .try_collect()
        .await
        .map_err(unavailable)?;
    rows.into_iter().map(|row| read_candidate(&row)).collect()
}

// formal: blocked — Wrap the original driver error text in the unavailable result. | MongoDB error text | The driver formats its own error. | turn_timeout_discovery::a_due_page_keeps_the_driver_text
fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

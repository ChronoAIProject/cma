//! Observe the bounded driver reply before selecting a pending index.

use mongodb::{bson::Document, Database};

use super::{entries, read_if_present, strict_missing};

type Result<T> = std::result::Result<T, &'static str>;

pub async fn strict_pending(
    database: &Database,
    collection: &str,
    desired: &Document,
    observe: impl FnOnce(&Document) -> Result<()>,
) -> Result<Vec<Document>> {
    strict_pending_if_present(database, collection, desired, observe)
        .await?
        .ok_or("Query index inventory unavailable")
}

pub async fn strict_pending_if_present(
    database: &Database,
    collection: &str,
    desired: &Document,
    observe: impl FnOnce(&Document) -> Result<()>,
) -> Result<Option<Vec<Document>>> {
    let Some(response) = read_if_present(database, collection).await? else {
        return Ok(None);
    };
    observe(&response)?;
    strict_missing(&entries(&response)?, desired).map(Some)
}

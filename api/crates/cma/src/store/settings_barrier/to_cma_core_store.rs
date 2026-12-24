//! Definitions that move to `cma-core-store`.

use super::*;

#[derive(Debug)]
pub(in super::super) enum Error {
    Driver(mongodb::error::Error),
    Unreadable,
}

/// Also used by existing model-budget writers. Missing/invalid evidence never
/// becomes an upsert, and the field must change even when policy is unlimited.
pub(in super::super) async fn increment(
    collection: &Collection<Document>,
    counter: &str,
    session: &mut ClientSession,
) -> Result<(), Error> {
    let result = collection
        .update_one(
            doc! {
                "_id": "platform", "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                "$or": [
                    {counter: {"$exists": false}},
                    {counter: {"$type": ["int", "long"], "$gte": 0_i64, "$lt": i64::MAX}},
                ],
            },
            doc! {"$inc": {counter: 1_i64}},
        )
        .session(session)
        .await
        .map_err(Error::Driver)?;
    if result.matched_count != 1 {
        return Err(Error::Unreadable);
    }
    Ok(())
}

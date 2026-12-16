//! Read-only startup compatibility boundary for billing and allocated capture.
use layer2_core::StoreError;
use mongodb::{
    bson::{doc, Document},
    Database,
};
use std::time::Duration;

pub(in crate::store) mod format_v1;
pub(in crate::store) mod usage_writer;

pub(in crate::store) fn exclude_known_envelopes(unsupported: Document) -> Document {
    doc! {"$and":[unsupported,{"$nor":[format_v1::recognized_envelopes()]}]}
}

pub(in crate::store) async fn require_legacy_compatible(
    database: &Database,
) -> Result<(), StoreError> {
    read_compatible(database).await.map(|_| ())
}

pub(in crate::store) async fn read_compatible(
    database: &Database,
) -> Result<usage_writer::Writer, StoreError> {
    let mut session = database
        .client()
        .start_session()
        .snapshot(true)
        .await
        .map_err(unavailable)?;
    let rows = read_rows(database, &mut session)
        .await
        .map_err(unavailable)?;
    decode(rows)
}

pub(in crate::store) async fn read_rows(
    database: &Database,
    session: &mut mongodb::ClientSession,
) -> mongodb::error::Result<Vec<Document>> {
    let mut cursor = database
        .collection::<Document>(super::settings::SETTINGS)
        .find(doc! {"_id":{"$in":[format_v1::STATE_ID,format_v1::FLOOR_ID,usage_writer::PREPARED_ID]}})
        .hint(mongodb::options::Hint::Name("_id_".into()))
        .limit(4)
        .max_time(Duration::from_secs(2))
        .session(&mut *session)
        .await?;
    let mut rows = Vec::new();
    while let Some(row) = cursor.next(&mut *session).await.transpose()? {
        rows.push(row);
    }
    Ok(rows)
}

pub(in crate::store) fn decode(
    mut rows: Vec<Document>,
) -> Result<usage_writer::Writer, StoreError> {
    let writer = usage_writer::decode(&mut rows)?;
    format_v1::decode_pair(rows)?
        .require_legacy_compatible()
        .map_err(|_| {
            StoreError::Malformed("billing authority execution protocol is unsupported".into())
        })?;
    Ok(writer)
}

fn malformed() -> StoreError {
    StoreError::Malformed("billing authority records are incomplete or unsupported".into())
}

fn unavailable(error: mongodb::error::Error) -> StoreError {
    crate::startup::observe_mongo_startup_error(&error);
    StoreError::Unavailable("billing authority compatibility read unavailable".into())
}

#[cfg(test)]
mod mongo_tests;
#[cfg(test)]
mod tests;

use crate::measured_delivery_plan::{
    delivery_cursor, measured_delivery_fields, measured_delivery_key, measured_delivery_stream,
};
use crate::measured_record_rules::current_measured_schema;
use crate::store::{
    measured_export_keys::{self as keys, KeyError},
    measured_export_records::{MeasuredRecordError, MeasuredStream},
};
use futures_util::TryStreamExt;
use mongodb::{bson::{doc, Document}, Collection};

pub enum MeasuredDeliveryError {
    Unavailable,
    Corrupt,
    Key(KeyError),
    Record(MeasuredRecordError),
}

// formal: core — Encode the original stream and source fields and the current measured schema. | measured_record_rules::current_measured_schema
pub fn delivery_document(namespace: &str, stream: &str, source: &str) -> Document {
    let prefix = keys::prefix("delivery", namespace);
    doc! {
        "_id":keys::id(&format!("{prefix}{stream}")),
        "document_schema_version":current_measured_schema(),
        "stream_id":stream,
        "source_stream":source,
    }
}

// formal: core — The MongoDB cursor follows the verified page, typed index and retained identity rules.
// | measured_delivery_plan::delivery_cursor | usage_export_key_rules::measured_page_start | measured_delivery_plan::measured_delivery_fields | measured_delivery_plan::measured_delivery_key | measured_delivery_plan::measured_delivery_stream
pub async fn measured_delivery_page(
    inventory: &Collection<Document>,
    namespace: &str,
    after: &str,
) -> Result<Vec<String>, MeasuredDeliveryError> {
    let prefix = keys::prefix("delivery", namespace);
    let after = delivery_cursor(after).map(|after| format!("{prefix}{after}"));
    let page = keys::page(&prefix, after.as_deref()).map_err(MeasuredDeliveryError::Key)?;
    let mut cursor = inventory
        .find(page)
        .sort(doc! {"_id":1})
        .limit(32)
        .await
        .map_err(|_| MeasuredDeliveryError::Unavailable)?;
    let mut result = Vec::new();
    while let Some(row) = cursor.try_next().await.map_err(|_| MeasuredDeliveryError::Unavailable)? {
        let stream = row.get_str("stream_id").map_err(|_| MeasuredDeliveryError::Unavailable)?;
        let source = row.get_str("source_stream").map_err(|_| MeasuredDeliveryError::Unavailable)?;
        if !measured_delivery_fields(row.get_i64("document_schema_version").ok(), stream, source) {
            return Err(MeasuredDeliveryError::Corrupt);
        }
        let key = keys::key(&row).map_err(MeasuredDeliveryError::Key)?;
        if !measured_delivery_key(key, &prefix, stream) {
            return Err(MeasuredDeliveryError::Corrupt);
        }
        let metadata = inventory
            .find_one(doc! {"_id":keys::id(&keys::stream(namespace, source))})
            .await
            .map_err(|_| MeasuredDeliveryError::Unavailable)?
            .ok_or(MeasuredDeliveryError::Corrupt)?;
        let retained = MeasuredStream::read(&metadata).map_err(MeasuredDeliveryError::Record)?;
        if !measured_delivery_stream(stream, &retained.id) {
            return Err(MeasuredDeliveryError::Corrupt);
        }
        result.push(stream.to_owned());
    }
    Ok(result)
}

#[cfg(test)]
#[path = "measured_delivery_tests.rs"]
mod tests;

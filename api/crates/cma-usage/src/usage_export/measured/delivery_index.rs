//! Typed delivery inventory entries for measured usage streams.

use super::{
    keys,
    records::{uuid, MeasuredStream},
    MeasuredFormatError,
};
use crate::usage_export::{
    completeness_rules::retained_text_matches,
    measured_delivery_rules::{delivery_cursor, measured_delivery_fields},
};
use mongodb::bson::{doc, Document};

// formal: no decision — Format the typed measured-delivery namespace prefix.
pub fn delivery_prefix(namespace: &str) -> String {
    keys::prefix("delivery", namespace)
}

// formal: no decision — Store the two stream identifiers under the same typed key used by the reader.
pub fn delivery_document(namespace: &str, stream: &str, source: &str) -> Document {
    let prefix = delivery_prefix(namespace);
    doc! {
        "_id":keys::id(&format!("{prefix}{stream}")),
        "document_schema_version":1_i64,
        "stream_id":stream,
        "source_stream":source,
    }
}

// formal: core — delivery_cursor chooses the first page or exact resume cursor. keys::page encodes the typed index range. | measured_usage::measured_delivery_index_keeps_exact_stream_custody
pub fn delivery_page(prefix: &str, after: &str) -> Result<Document, MeasuredFormatError> {
    let after = delivery_cursor(after).map(|after| format!("{prefix}{after}"));
    keys::page(prefix, after.as_deref())
}

pub struct DeliveryIndex<'a> {
    pub stream: &'a str,
    pub source_stream: &'a str,
}

impl<'a> DeliveryIndex<'a> {
    // formal: blocked — BSON field and typed key extraction are opaque. measured_delivery_fields and retained_text_matches prove version, identifier grammar and exact key custody. | measured_usage::measured_delivery_index_keeps_exact_stream_custody
    pub fn read(row: &'a Document, prefix: &str) -> Result<Self, MeasuredFormatError> {
        let stream = row
            .get_str("stream_id")
            .map_err(|_| MeasuredFormatError::Unavailable)?;
        let source_stream = row
            .get_str("source_stream")
            .map_err(|_| MeasuredFormatError::Unavailable)?;
        if !measured_delivery_fields(
            row.get_i64("document_schema_version").ok(),
            uuid(stream),
            uuid(source_stream),
        ) {
            return Err(MeasuredFormatError::Corrupt);
        }
        let key = keys::key(row)?;
        if !retained_text_matches(Some(key), &format!("{prefix}{stream}")) {
            return Err(MeasuredFormatError::Corrupt);
        }
        Ok(Self {
            stream,
            source_stream,
        })
    }

    // formal: core — The retained BSON stream supplies its identity to retained_text_matches. | measured_usage::measured_delivery_index_keeps_exact_stream_custody
    pub fn matches_stream(&self, metadata: &MeasuredStream) -> bool {
        retained_text_matches(Some(self.stream), &metadata.id)
    }
}

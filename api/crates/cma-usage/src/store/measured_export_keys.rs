use crate::usage_export_key_rules::{measured_key_shape, measured_page_start, MeasuredPageStart};
use mongodb::bson::{doc, Document};

const FIELD: &str = "measured_usage_v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyError {
    Unavailable,
    Corrupt,
}

// formal: no decision — Format each namespace byte as two lowercase hexadecimal digits.
pub fn prefix(kind: &str, namespace: &str) -> String {
    let namespace: String = namespace
        .as_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("{kind}/{namespace}/")
}

// formal: no decision — Project the key into its single BSON field.
pub fn id(key: &str) -> Document {
    doc! {FIELD:key}
}

// formal: core — The BSON getters supply typed fields and measured_key_shape checks exact arity. | usage_export_key_rules::measured_key_shape
pub fn key(row: &Document) -> Result<&str, KeyError> {
    let id = row.get_document("_id").map_err(|_| KeyError::Unavailable)?;
    if !measured_key_shape(id.len()) {
        return Err(KeyError::Corrupt);
    }
    id.get_str(FIELD).map_err(|_| KeyError::Unavailable)
}

// formal: core — BSON encodes the proved page start and the successor of the trailing delimiter. | usage_export_key_rules::measured_page_start
pub fn page(prefix: &str, after: Option<&str>) -> Result<Document, KeyError> {
    let start = measured_page_start(prefix, after).ok_or(KeyError::Corrupt)?;
    let stem = prefix.strip_suffix('/').ok_or(KeyError::Corrupt)?;
    let mut range = doc! {"$lt":id(&format!("{stem}0"))};
    match start {
        MeasuredPageStart::Prefix => range.insert("$gte", id(prefix)),
        MeasuredPageStart::After(after) => range.insert("$gt", id(after)),
    };
    Ok(doc! {"_id":range})
}

// formal: no decision — Append the retained source identity to the stream prefix.
pub fn stream(namespace: &str, source: &str) -> String {
    format!("{}{source}", prefix("stream", namespace))
}

// formal: no decision — Format a fact-head key with its fixed-width minute.
pub fn head(stream: &str, minute: u64) -> String {
    format!("head/{stream}/{minute:016x}")
}

// formal: no decision — Format a hold key with its fixed-width minute.
pub fn hold(stream: &str, minute: u64) -> String {
    format!("hold/{stream}/{minute:016x}")
}

// formal: no decision — Format the binding prefix.
pub fn bridge(binding: &str) -> String {
    format!("binding/{binding}/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn namespace_encoding_and_typed_ids_cannot_alias_source_or_transport_keys() {
        assert_ne!(prefix("stream", "a/b"), prefix("stream/a", "b"));
        assert_ne!(
            id("stream/fixture"),
            doc! {"usage_transport_namespace":"stream/fixture"}
        );
        let prefix = prefix("stream", "fixture");
        assert!(page(&prefix, Some("stream/foreign/id")).is_err());
        assert!(page(&prefix, Some(&format!("{prefix}source"))).is_ok());
    }

    #[test]
    fn measured_inventory_bounds_use_typed_bson_ids() {
        let prefix = prefix("stream", "s/é");
        assert_eq!(prefix, "stream/732fc3a9/");
        assert_eq!(
            page(&prefix, None).unwrap(),
            doc! { "_id": {
                "$lt": { "measured_usage_v1": "stream/732fc3a90" },
                "$gte": { "measured_usage_v1": "stream/732fc3a9/" },
            }}
        );
        assert_eq!(
            page(&prefix, Some("stream/732fc3a9/source")).unwrap(),
            doc! { "_id": {
                "$lt": { "measured_usage_v1": "stream/732fc3a90" },
                "$gt": { "measured_usage_v1": "stream/732fc3a9/source" },
            }}
        );
        assert!(page("stream/é/", None).is_err());
        assert!(page("stream/732fc3a9", None).is_err());
        assert!(page(&prefix, Some("stream/foreign/source")).is_err());
        assert_eq!(
            key(&doc! { "_id": {"measured_usage_v1": "source"} }),
            Ok("source")
        );
        assert_eq!(
            key(&doc! { "_id": {"measured_usage_v1": "source", "other": 1} }),
            Err(KeyError::Corrupt),
        );
        assert_eq!(key(&doc! { "_id": "source" }), Err(KeyError::Unavailable));
        assert_eq!(
            key(&doc! { "_id": {"measured_usage_v1": 1} }),
            Err(KeyError::Unavailable),
        );
    }
}

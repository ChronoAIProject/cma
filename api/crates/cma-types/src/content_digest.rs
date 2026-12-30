use serde::ser::{SerializeMap, SerializeSeq};
use serde::{Serialize, Serializer};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub mod order;
pub mod tree;

use tree::{canonicalize, JsonTree};

/// SHA-256 of canonical JSON with recursively sorted keys and no whitespace.
// formal: core — Canonicalize the JSON value before serializing and hashing. | serde | The canonical tree is proved on the real recursive implementation. Serde provides value conversion and compact bytes. SHA-256 and hex rendering remain library effects. | content_digest::tree::canonicalize
pub fn content_digest<T: Serialize>(content: &T) -> Result<String, serde_json::Error> {
    let value = serde_json::to_value(content)?;
    let original = json_tree(&value);
    let canonical = canonicalize(&original);
    let bytes = serde_json::to_vec(&CanonicalJson(&canonical))?;
    let digest = Sha256::digest(bytes);
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

// formal: blocked — Project Serde value variants with each original key, position and borrowed scalar. | serde | serde_json::Value is a library type. The adapter borrows original scalar values and keys, and visits each array position in its original order. | checks::basics::canonical_content_digest
fn json_tree(value: &Value) -> JsonTree<'_, Value> {
    match value {
        Value::Array(items) => JsonTree::Array(items.iter().map(json_tree).collect()),
        Value::Object(entries) => JsonTree::Object(
            entries
                .iter()
                .map(|(key, child)| (key.as_str(), json_tree(child)))
                .collect(),
        ),
        scalar => JsonTree::Scalar(scalar),
    }
}

struct CanonicalJson<'a>(&'a JsonTree<'a, Value>);

impl Serialize for CanonicalJson<'_> {
    // formal: blocked — Serialize the ordered tree using Serde's map, sequence and scalar calls. | serde | Serde Serializer consumes the same preserved input scalars and exact child order, and returns original serializer errors. | checks::basics::canonical_content_digest
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            JsonTree::Scalar(value) => value.serialize(serializer),
            JsonTree::Array(items) => {
                let mut array = serializer.serialize_seq(Some(items.len()))?;
                for item in items {
                    array.serialize_element(&CanonicalJson(item))?;
                }
                array.end()
            }
            JsonTree::Object(entries) => {
                let mut object = serializer.serialize_map(Some(entries.len()))?;
                for (key, value) in entries {
                    object.serialize_entry(key, &CanonicalJson(value))?;
                }
                object.end()
            }
        }
    }
}

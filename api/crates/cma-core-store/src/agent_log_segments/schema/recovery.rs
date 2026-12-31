//! The frozen S5 carrier shape is shared with its typed codec and discovery.
use crate::agent_capacity_recovery::{FORMAT2_INDEXES, FORMAT2_SCHEMA};
use mongodb::{bson::Document, IndexModel};
use std::sync::LazyLock;

// formal: no decision — Decode the frozen recovery validator once.
pub(super) fn validator() -> Document {
    static DEFINITION: LazyLock<Document> = LazyLock::new(|| {
        serde_json::from_str(FORMAT2_SCHEMA)
            .expect("the frozen recovery validator must be valid BSON-compatible JSON")
    });
    DEFINITION.clone()
}

// formal: no decision — Decode the frozen recovery indexes once.
pub(super) fn indexes() -> Vec<IndexModel> {
    static DEFINITIONS: LazyLock<Vec<IndexModel>> = LazyLock::new(|| {
        // Deserialize directly: preserve the authored compound-key order and
        // exact integer bounds without an intermediate unordered JSON map.
        serde_json::from_str(FORMAT2_INDEXES)
            .expect("the frozen recovery indexes must be valid index models")
    });
    DEFINITIONS.clone()
}

use super::{
    inventory::{inventory_resume, InventoryIndex},
    EvidenceError,
};
use mongodb::bson::Document;

// formal: blocked — BSON supplies the retained index fields. inventory_resume proves custody and whether the cursor can advance. | allocated_inventory_checks_custody_before_resuming
pub fn read_inventory<'a>(
    row: &'a Document,
    issuer: &str,
) -> Result<Option<(&'a str, i64)>, EvidenceError> {
    inventory_resume(
        InventoryIndex {
            version: row.get_i64("document_schema_version").ok(),
            issuer: row.get_str("owner_issuer").ok(),
            registered: row.get_i64("registered").ok(),
            unresolved: row.get_i64("owner_kind_unresolved").ok(),
            complete: row.get_bool("complete").ok(),
            after: row.get_str("after").ok(),
        },
        issuer,
    )
}

pub use super::inventory::{inventory_advance, inventory_limit};

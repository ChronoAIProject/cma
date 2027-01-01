//! Concrete audit targets support ownership protection before identity rewriting.
use super::activity_target_rules::sandbox_activity_range;
use mongodb::bson::Document;

// formal: core — Read a scalar activity target and apply the checked Sandbox identity grammar. | BSON and UTF-8 slicing | Return exactly the checked byte range from the original target string. | store::account_erasure::activity_target_rules::sandbox_activity_range
pub(super) fn sandbox_target(row: &Document) -> Option<&str> {
    let target = row
        .get_document("record")
        .ok()?
        .get_document("target")
        .ok()?;
    let resource = target.get_str("id").ok()?;
    let (start, end) = sandbox_activity_range(target.get_str("kind").ok(), resource.as_bytes())?;
    resource.get(start..end)
}

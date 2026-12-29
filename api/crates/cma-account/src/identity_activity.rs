//! Concrete audit targets support ownership protection before identity rewriting.
use crate::erasure::sandbox_activity_id_admitted;
use mongodb::bson::Document;

pub fn sandbox_target(row: &Document) -> Option<&str> {
    let target = row
        .get_document("record")
        .ok()?
        .get_document("target")
        .ok()?;
    let kind = target.get_str("kind").ok()?;
    let resource = target.get_str("id").ok()?.strip_prefix("sandbox:")?;
    let id = resource.strip_suffix(":events").unwrap_or(resource);
    sandbox_activity_id_admitted(kind, id.as_bytes()).then_some(id)
}

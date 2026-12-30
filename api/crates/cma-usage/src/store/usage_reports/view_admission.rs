//! Retained report pointer authority and capacity.

use super::retirement::VIEW_KIND;
use crate::{
    report_view_admission_rules::{report_view_pointer, ViewPointer},
    sandbox_metrics::{MetricsError, Result, Scope},
};
use mongodb::bson::Document;

pub use crate::report_view_admission_rules::{
    report_reservation_room, report_view_capacity, report_view_revision, ViewCapacity,
};

// formal: core — Read the typed BSON fields and wire them to report_view_pointer. | report_view_admission::view_admission_keeps_exact_custody_and_capacity
pub fn check_view_pointer(pointer: &Document, version: i64, scope: &Scope) -> Result<()> {
    let fields = ViewPointer {
        version: pointer.get_i64("document_schema_version").ok(),
        kind: pointer.get_str("kind").ok(),
        principal: pointer.get_str("principal").ok(),
        admin: pointer.get_bool("admin").ok(),
    };
    report_view_pointer(fields, version, VIEW_KIND, &scope.principal, scope.admin)
        .then_some(())
        .ok_or(MetricsError::Unavailable)
}

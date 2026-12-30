//! Check stored parent evidence used during Agent command reservation.

use mongodb::bson::{Bson, Document};

pub mod rules;

use rules::{LeaseField, ParentReader};

// formal: core — Inspect the original op_lease BSON path and classify the required parent read. | command_reservation_fence::rules::parent_reader
pub fn parent_read(row: &Document, expected: Option<u64>) -> ParentReader {
    let retained = match row.get("op_lease") {
        None | Some(Bson::Null) => LeaseField::Absent,
        Some(Bson::Document(lease)) => match lease.get("op_fence") {
            Some(Bson::Int32(value)) => LeaseField::Integer(i64::from(*value)),
            Some(Bson::Int64(value)) => LeaseField::Integer(*value),
            _ => LeaseField::Invalid,
        },
        _ => LeaseField::Invalid,
    };
    rules::parent_reader(expected, retained)
}

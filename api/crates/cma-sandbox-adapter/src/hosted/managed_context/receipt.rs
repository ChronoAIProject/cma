use sha2::{Digest as _, Sha256};
use std::fmt::Write as _;

use super::receipt_policy::receipt_fields;
pub use super::receipt_policy::ManagedContextReceiptFields;

// formal: core — Serialize the checked borrowed fields directly into the standard SHA-256 API. | hosted::managed_context::receipt_policy::receipt_fields
pub fn receipt(fields: ManagedContextReceiptFields<'_>) -> String {
    let mut hash = Sha256::new();
    serde_json::to_writer(&mut hash, &receipt_fields(fields))
        .expect("borrowed scalar receipt fields serialize to a digest infallibly");
    let mut receipt = String::with_capacity(64);
    write!(&mut receipt, "{:x}", hash.finalize()).expect("String formatting is infallible");
    receipt
}

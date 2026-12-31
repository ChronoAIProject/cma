//! Stored erasure receipts and identity-free audit events.

mod completion_proof;
mod events;
mod records;

pub use completion_proof::{completion_sha256, COMPLETION_SHA256};
pub use events::event_document;
pub use records::{
    active_hash, date, key_hash, read_record, record_document, recover_subject_hash, request_keys,
};

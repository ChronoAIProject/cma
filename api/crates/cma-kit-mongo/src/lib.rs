//! MongoDB driver primitives for persistence adapters.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

mod bson_values;
mod durability;
pub mod guarded;
mod guarded_error_rules;
pub mod index_inventory;
pub mod integer;
mod records;
pub mod retry;
pub mod session;
mod snapshot_collection;
pub mod topology;
pub mod transactions;

pub use bson_values::{record_bson, signed, unsigned};
pub use durability::majority_collection;
pub use records::{read_record, require_version};
pub use snapshot_collection::snapshot_collection;

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");

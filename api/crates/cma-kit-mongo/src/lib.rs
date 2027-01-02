//! MongoDB driver primitives for persistence adapters.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

mod bson_values;
mod durability;
pub mod index_inventory;
pub mod integer;
pub mod retry;
pub mod session;
mod snapshot_collection;
pub mod topology;
pub mod transactions;

pub use bson_values::{read_record, record_bson, require_version, signed, unsigned};
pub use durability::majority_collection;
pub use snapshot_collection::snapshot_collection;

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");

pub mod guarded_write_rules;

pub mod guarded_mutation_rules;

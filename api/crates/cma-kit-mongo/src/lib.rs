//! MongoDB driver primitives for persistence adapters.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

mod bson_values;
pub mod checkpoints;
pub mod client_options;
pub mod diagnostics;
mod durability;
pub mod explain_plan;
pub mod index_abort;
pub mod index_build;
pub mod index_inventory;
pub mod integer;
pub mod isolation;
pub mod migrations;
pub mod point_read;
pub mod presence_probe;
pub mod private_artifact;
pub mod read_consumption;
pub mod retry;
pub mod session;
mod snapshot_collection;
pub mod snapshot_read;
pub mod topology;
pub mod transactions;

pub use bson_values::{record_bson, signed, unsigned};
pub use durability::majority_collection;
pub use snapshot_collection::snapshot_collection;

mod proof_annotations {
    // Keep proof statements out of the ordinary Rust build.
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($step:tt)*) => {};
    }
    pub(crate) use proof;
}

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");

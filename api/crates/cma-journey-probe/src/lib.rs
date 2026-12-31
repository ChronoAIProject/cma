//! Identifier grammar shared by the Journey Probe and its proof client.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod config {
    mod identifier;
    pub use identifier::identifier;
}

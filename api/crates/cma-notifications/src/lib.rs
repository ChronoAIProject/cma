//! In-app notifications for authenticated CMA users.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod inbox;
pub mod rules;
pub mod service;
pub mod store;
pub mod triggers;

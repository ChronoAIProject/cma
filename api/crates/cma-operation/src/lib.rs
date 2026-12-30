//! Deterministic transitions for operation custody and effects.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod attempt;
pub mod claim;

pub mod outcome;

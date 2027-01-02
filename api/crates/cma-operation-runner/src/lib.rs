//! Choose operation custody and dispatch scope from observed store and membership facts.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod agent_create_end;
pub mod agent_model_validation;
pub mod claim;
pub mod discovery;
pub mod memory_effect;
pub mod memory_write;
pub mod owner_observation;
pub mod receiver;
pub mod routing;

pub mod receiver_claim_rules;
pub mod receiver_custody_rules;
pub mod receiver_renewal;
pub mod transaction;
pub mod writer;

pub mod fenced_timeout;
pub mod ownership;
pub mod receiver_maintenance;
pub mod removal;
pub mod workspace;
pub mod turn_publication;


pub mod agent_worktree_recovery;

pub mod receiver_claim_rules;
pub mod receiver_custody_rules;

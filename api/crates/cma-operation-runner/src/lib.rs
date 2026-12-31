//! Choose operation custody and dispatch scope from observed store and membership facts.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod agent_create_end;
pub mod claim;
pub mod configuration;
pub mod discovery;
pub mod drain_episode;
pub mod memory_effect;
pub mod memory_write;
pub mod receiver;
pub mod receiver_renewal;
pub mod routing;
pub mod transaction;
pub mod writer;

pub mod agent_ownership;
pub mod contained_drain;
pub mod containment;
pub mod fenced_timeout;
pub mod legacy_drain;
pub mod manager_renewal;
pub mod ownership;
pub mod receiver_maintenance;
pub mod removal;
pub mod retirement;
pub mod retry_schedule;
pub mod shard_lifecycle;
pub mod shard_router;
pub mod work_telemetry;
pub mod workspace;

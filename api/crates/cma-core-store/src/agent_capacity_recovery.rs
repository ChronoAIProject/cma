//! Persisted MongoDB definitions for Agent capacity recovery work.

pub mod accepted_authority;
pub mod accepted_owner;
pub mod admission;
pub mod admission_source;
pub mod agent_fence;
pub mod authority;
pub mod carrier_discriminators;
pub mod carrier_envelope;
pub mod carrier_fields;
pub mod carrier_key;
pub mod carrier_nullable;
pub mod carrier_replace;
pub mod carrier_scalars;
pub mod checkpoint_source;
pub mod commit_result;
pub mod current_result;
pub mod discovery;
pub mod lineage;
pub mod lineage_bounds;
pub mod lineage_cursor;
pub mod observations;
pub mod original_open;
pub mod parent_fence;
pub mod policy_fence;
pub mod preparation;
pub mod presence;
pub mod receipt_binding;
pub mod receipt_read;
pub mod receipts;
pub mod records;
pub mod restart;
pub mod restart_route;
pub mod result_rules;
pub mod settlement;
pub mod settlement_claim;
pub mod settlement_quota;
pub mod source;
pub mod source_receipt;
pub mod status;
pub mod status_projection;
pub mod transactions;
pub mod worker;

/// The collection that stores recovery work and its results.
pub const COLLECTION: &str = "agent_capacity_recovery_work";

/// JSON validator for the stored format-2 work and result.
pub const FORMAT2_SCHEMA: &str = include_str!("agent_capacity_recovery/format2.schema.json");

/// Ordered JSON index definitions for the format-2 collection.
pub const FORMAT2_INDEXES: &str = include_str!("agent_capacity_recovery/format2.indexes.json");

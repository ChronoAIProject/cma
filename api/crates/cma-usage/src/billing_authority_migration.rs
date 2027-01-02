//! The offline V1 billing authority migration plan.

use crate::billing_authority::ACTIVATION_BLOCKERS;
use crate::billing_authority_format;
use crate::billing_migration_rules::{
    billing_migration_command, BillingMigrationCommand, BILLING_AUTHORITY_MIGRATION,
};
use serde_json::{json, Value};

// Preserve the published V1 checksum from the migration ID and its original format_v1.rs.
const V1_CHECKSUM: &str = "d2da3724817b78d23650a856d3999fd0eaa49aacfa6ebf742f0d86ed5423d0d4";

// formal: core — Only the proved exact CLI invocation receives the fixed offline plan. | billing_migration_rules::billing_migration_command
pub fn command(arguments: &[String]) -> Option<Result<Value, &'static str>> {
    match billing_migration_command(arguments) {
        BillingMigrationCommand::Unclaimed => None,
        BillingMigrationCommand::Plan => Some(Ok(json!({
            "migration": BILLING_AUTHORITY_MIGRATION,
            "checksum": V1_CHECKSUM,
            "phase": "expand",
            "mode": "plan_only",
            "writes": false,
            "apply_available": false,
            "activation_ready": false,
            "collection": "platform_settings",
            "new_collections": [],
            "new_indexes": [],
            "proposed_documents": billing_authority_format::proposed_documents(),
            "activation_blockers": ACTIVATION_BLOCKERS,
            "reader_compatibility": "both absent or supported prepared legacy epoch zero only",
            "future_preparation": "atomically install both records; permanently retain the reader floor",
            "startup": {"ddl":false,"backfill":false,"authority_writes":false},
            "legacy_obligations": "retain original funding, policy, period, partition and recovery identities",
            "fleet_readiness": "not established by reader compatibility or optional transport membership"
        }))),
        BillingMigrationCommand::Refused => Some(Err(
            "billing authority foundation provides only --migration-plan; no apply or status capability",
        )),
    }
}

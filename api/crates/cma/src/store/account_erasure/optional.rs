//! Fresh namespace and command authority receipts, never persisted capabilities.
use super::residue_rules::{namespace_absence_allowed, observed_any};
use super::{CohortBlock, Error};
use crate::store::{
    agent_observation, allocation_buckets, creation_outcomes, durability::majority_collection,
    migrations::usage_projections,
};
use cma_notifications::rules::{
    NOTIFICATION_COMMANDS, NOTIFICATION_ITEMS, NOTIFICATION_RECEIPTS, NOTIFICATION_USER_STATE,
};
use mongodb::{
    bson::{doc, Document},
    error::ErrorKind,
    Database,
};

use std::collections::BTreeSet;

pub(super) struct Receipt {
    pub allocation_absent: bool,
    pub observer_absent: bool,
    pub creation_proofs_absent: bool,
    pub usage_projections_absent: bool,
    pub active_log_proofs_absent: bool,
    pub legacy_answer_proofs_absent: bool,
    pub guild_shares_absent: bool,
    pub guild_launch_grants_absent: bool,
    pub guild_launch_uses_absent: bool,
    pub guild_launch_marks_absent: bool,
    pub account_notices_absent: bool,
    pub notification_namespaces_absent: BTreeSet<&'static str>,
    pub credit_standing_absent: bool,
    pub pool_claim_leases_absent: bool,
    pub execution_namespaces: BTreeSet<String>,
}
impl Receipt {
    // formal: core — Skip only an exact optional namespace with an absence receipt. | Namespace catalogue | Submit every named optional absence and the managed-execution condition to the checked fold. | store::account_erasure::residue_rules::observed_any
    pub fn skips(&self, collection: &str) -> bool {
        observed_any(&[
            self.notification_namespaces_absent.contains(collection),
            super::resource_execution::managed(collection)
                && !self.execution_namespaces.contains(collection),
            self.allocation_absent && collection == allocation_buckets::COLLECTION,
            self.observer_absent && collection == agent_observation::COLLECTION,
            self.creation_proofs_absent && collection == creation_outcomes::COLLECTION,
            self.usage_projections_absent && collection == usage_projections::COLLECTION,
            self.active_log_proofs_absent
                && collection == crate::store::agent_log_segments::active_proof::COLLECTION,
            self.legacy_answer_proofs_absent
                && collection == crate::store::legacy_answer::COLLECTION,
            self.guild_shares_absent && collection == crate::store::guild_shares::COLLECTION,
            self.guild_launch_grants_absent && collection == crate::store::guild_launch::GRANTS,
            self.guild_launch_uses_absent && collection == crate::store::guild_launch::USES,
            self.guild_launch_marks_absent && collection == crate::store::guild_launch::MARKS,
            self.account_notices_absent && collection == crate::store::account_notices::COLLECTION,
            self.credit_standing_absent
                && collection == cma_usage::credit_standing::CREDIT_STANDING_COLLECTION,
            self.pool_claim_leases_absent
                && collection == cma_service_migrations::warm_pool_v2::POOL_CLAIM_LEASES,
        ])
    }
}

pub(super) fn failure(
    error: mongodb::error::Error,
    collection: &'static str,
    operation: &'static str,
) -> Error {
    if matches!(error.kind.as_ref(), ErrorKind::Command(command) if command.code == 13) {
        return Error::cohort(CohortBlock::CollectionAuthority {
            collection,
            operation,
        });
    }
    error.into()
}

pub(super) async fn inspect(
    db: &Database,
    allocation_rollups_enabled: Option<bool>,
    agent_shared_observation: Option<bool>,
) -> Result<Receipt, Error> {
    let mut notification_namespaces_absent = BTreeSet::new();
    for collection in [
        NOTIFICATION_ITEMS,
        NOTIFICATION_COMMANDS,
        NOTIFICATION_RECEIPTS,
        NOTIFICATION_USER_STATE,
    ] {
        if absent(db, collection, Some(false)).await? {
            notification_namespaces_absent.insert(collection);
        }
    }
    Ok(Receipt {
        notification_namespaces_absent,
        allocation_absent: absent(
            db,
            allocation_buckets::COLLECTION,
            allocation_rollups_enabled,
        )
        .await?,
        observer_absent: absent(db, agent_observation::COLLECTION, agent_shared_observation)
            .await?,
        // Disabling the reader can leave proofs that still belong to this owner.
        creation_proofs_absent: absent(db, creation_outcomes::COLLECTION, Some(false)).await?,
        usage_projections_absent: absent(db, usage_projections::COLLECTION, Some(false)).await?,
        active_log_proofs_absent: absent(
            db,
            crate::store::agent_log_segments::active_proof::COLLECTION,
            Some(false),
        )
        .await?,
        legacy_answer_proofs_absent: absent(
            db,
            crate::store::legacy_answer::COLLECTION,
            Some(false),
        )
        .await?,
        // Turning the switch off keeps the shares already recorded for this owner.
        guild_shares_absent: absent(db, crate::store::guild_shares::COLLECTION, Some(false))
            .await?,
        // Grants and their uses stay the owner's with every switch off.
        guild_launch_grants_absent: absent(db, crate::store::guild_launch::GRANTS, Some(false))
            .await?,
        guild_launch_uses_absent: absent(db, crate::store::guild_launch::USES, Some(false)).await?,
        // Its own schema step creates this one, later than the two above.
        guild_launch_marks_absent: absent(db, crate::store::guild_launch::MARKS, Some(false))
            .await?,
        // A notice not yet acted on still names its person with the switch off.
        account_notices_absent: absent(db, crate::store::account_notices::COLLECTION, Some(false))
            .await?,
        credit_standing_absent: absent(
            db,
            cma_usage::credit_standing::CREDIT_STANDING_COLLECTION,
            Some(false),
        )
        .await?,
        pool_claim_leases_absent: absent(
            db,
            cma_service_migrations::warm_pool_v2::POOL_CLAIM_LEASES,
            Some(false),
        )
        .await?,
        execution_namespaces: super::resource_execution::namespaces(db).await?,
    })
}

// formal: core — An actual complete absence read can skip only a disabled optional namespace. | MongoDB listCollections | Require exact absence and an explicit off switch before skipping permission checks. | store::account_erasure::residue_rules::namespace_absence_allowed
pub(super) async fn absent(
    db: &Database,
    name: &'static str,
    enabled: Option<bool>,
) -> Result<bool, Error> {
    // Explicitly require complete database metadata authority. A filtered
    // authorizedCollections=true response can never prove namespace absence.
    let names = db
        .list_collection_names()
        .filter(doc! {"name":name})
        .authorized_collections(false)
        .await
        .map_err(|error| failure(error, name, "listCollections"))?;
    if namespace_absence_allowed(enabled, names.iter().any(|found| found == name)) {
        return Ok(true);
    }
    // Exercise the actual credential, including inherited/shared grants. Both
    // selectors are impossible, so permission probes cannot read or erase a
    // tenant row, or create an absent namespace. Never turn a denial into zero.
    let collection = majority_collection::<Document>(db, name);
    collection
        .find_one(doc! {"_id":{"$in":[]}})
        .projection(doc! {"_id":1})
        .await
        .map_err(|error| failure(error, name, "find"))?;
    collection
        .delete_many(doc! {"_id":{"$in":[]}})
        .await
        .map_err(|error| failure(error, name, "remove"))?;
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_disabled_and_observed_absent_can_skip() {
        assert!(namespace_absence_allowed(Some(false), false));
        assert!(!namespace_absence_allowed(Some(false), true));
        assert!(!namespace_absence_allowed(Some(true), false));
        assert!(!namespace_absence_allowed(None, false));
    }
}

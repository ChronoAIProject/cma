//! Fresh namespace and command authority receipts, never persisted capabilities.
use super::residue_rules::{namespace_absence_allowed, skips_namespace, NamespaceAbsence};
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
    pub usage_projections_absent: bool,
    namespaces: Vec<NamespaceAbsence<'static>>,
    pub execution_namespaces: BTreeSet<String>,
}
impl Receipt {
    // formal: core — Skip only an exact optional namespace with an absence receipt. | Namespace catalogue | Submit the previously observed names and the requested execution namespace to the checked selector. | store::account_erasure::residue_rules::skips_namespace
    pub fn skips(&self, collection: &str) -> bool {
        skips_namespace(
            collection,
            &self.namespaces,
            super::resource_execution::managed(collection),
            self.execution_namespaces.contains(collection),
        )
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
    let mut namespaces = Vec::new();
    for (collection, enabled) in [
        (NOTIFICATION_ITEMS, Some(false)),
        (NOTIFICATION_COMMANDS, Some(false)),
        (NOTIFICATION_RECEIPTS, Some(false)),
        (NOTIFICATION_USER_STATE, Some(false)),
        (allocation_buckets::COLLECTION, allocation_rollups_enabled),
        (agent_observation::COLLECTION, agent_shared_observation),
        (creation_outcomes::COLLECTION, Some(false)),
        (usage_projections::COLLECTION, Some(false)),
        (
            crate::store::agent_log_segments::active_proof::COLLECTION,
            Some(false),
        ),
        (crate::store::legacy_answer::COLLECTION, Some(false)),
        (crate::store::guild_shares::COLLECTION, Some(false)),
        (crate::store::guild_launch::GRANTS, Some(false)),
        (crate::store::guild_launch::USES, Some(false)),
        (crate::store::guild_launch::MARKS, Some(false)),
        (crate::store::account_notices::COLLECTION, Some(false)),
        (
            cma_usage::credit_standing::CREDIT_STANDING_COLLECTION,
            Some(false),
        ),
        (
            cma_service_migrations::warm_pool_v2::POOL_CLAIM_LEASES,
            Some(false),
        ),
    ] {
        namespaces.push(NamespaceAbsence {
            collection,
            absent: absent(db, collection, enabled).await?,
        });
    }
    Ok(Receipt {
        allocation_absent: skips_namespace(allocation_buckets::COLLECTION, &namespaces, false, false),
        observer_absent: skips_namespace(agent_observation::COLLECTION, &namespaces, false, false),
        usage_projections_absent: skips_namespace(usage_projections::COLLECTION, &namespaces, false, false),
        namespaces,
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

    #[test]
    fn optional_receipt_binds_each_absence_to_its_collection() {
        use crate::store::guild_launch::{GRANTS, USES};
        use crate::store::resource_access::execution::erasure::GRANTS as EXECUTION_GRANTS;

        let mut receipt = Receipt {
            allocation_absent: false,
            observer_absent: false,
            usage_projections_absent: false,
            namespaces: vec![
                NamespaceAbsence { collection: GRANTS, absent: true },
                NamespaceAbsence { collection: USES, absent: false },
                NamespaceAbsence { collection: NOTIFICATION_RECEIPTS, absent: true },
                NamespaceAbsence {
                    collection: cma_usage::credit_standing::CREDIT_STANDING_COLLECTION,
                    absent: true,
                },
            ],
            execution_namespaces: BTreeSet::from([EXECUTION_GRANTS.to_owned()]),
        };
        assert!(receipt.skips(GRANTS));
        assert!(!receipt.skips(USES));
        assert!(receipt.skips(NOTIFICATION_RECEIPTS));
        assert!(!receipt.skips(NOTIFICATION_ITEMS));
        assert!(receipt.skips(cma_usage::credit_standing::CREDIT_STANDING_COLLECTION));
        assert!(!receipt.skips("guild_launch_grants_other"));
        assert!(!receipt.skips(EXECUTION_GRANTS));
        receipt.execution_namespaces.clear();
        assert!(receipt.skips(EXECUTION_GRANTS));
    }
}

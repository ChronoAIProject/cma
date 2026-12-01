use super::*;

use crate::store::native_cold_pool_retirements::COLLECTION as COLD_POOL_RETIREMENTS;

pub(super) fn actions_for(collection: &str) -> &'static [&'static str] {
    if collection == super::super::legacy_answer::COLLECTION {
        // Serving only reads evidence. Account erasure removes it with its Agent.
        &["find", "remove", "listIndexes"]
    } else if collection == COLD_POOL_RETIREMENTS {
        // The worker reads and upserts lease and receipt rows using the default _id index.
        &["find", "insert", "update"]
    } else {
        ACTIONS
    }
}

pub(super) fn role_with_index_operation(
    database: &str,
    metadata_collections: &[&str],
    migration_ledger: bool,
    include_optional: bool,
) -> Document {
    let mut grants: Vec<_> = COLLECTIONS
        .iter()
        .filter(|name| {
            !MEASURED_APPEND_ONLY.contains(name)
                && **name != retained_consents::COLLECTION
                && **name != MEASURED_MANIFESTS
                && **name != USAGE_PROJECTIONS
        })
        .filter(|name| include_optional || !OPTIONAL_COLLECTIONS.contains(name))
        .map(|name| {
            let mut actions = actions_for(name).to_vec();
            if *name == "binding_conversations" {
                actions.push("dropIndex");
            }
            if metadata_collections.contains(name) {
                actions.extend_from_slice(ACTIVITY_INSPECTION_ACTIONS);
            }
            doc! {"resource":{"db":database,"collection":*name},"actions":actions}
        })
        .collect();
    if migration_ledger {
        grants.push(
            doc! {"resource":{"db":database,"collection":MIGRATION_COLLECTION},"actions":MIGRATION_ACTIONS},
        );
    }
    if include_optional {
        grants.push(doc! {"resource":{"db":database,"collection":USAGE_PROJECTIONS},"actions":USAGE_PROJECTION_ACTIONS});
        // Detached legal receipts have no account or Sandbox selector. Their
        // writer can create the namespace and append receipts only.
        grants.push(doc! {"resource":{"db":database,"collection":retained_consents::COLLECTION},"actions":retained_consents::ACTIONS});
        grants.push(doc! {"resource":{"db":database,"collection":MEASURED_MANIFESTS},"actions":MEASURED_MANIFEST_ACTIONS});
        for &collection in MEASURED_APPEND_ONLY {
            grants.push(doc! {"resource":{"db": database,"collection": collection},"actions": MEASURED_CUSTODY_ACTIONS});
        }
    }
    grants.push(doc! {"resource":{"db":database,"collection":""},"actions":["listCollections"]});
    doc! {"createRole":"cma_am_runtime","privileges":grants,"roles":[]}
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::Bson;

    #[test]
    fn cold_pool_retirement_grant_is_optional_and_limited_to_upserts() {
        let mut optional = role("cma").get_array("privileges").unwrap().clone();
        let index = optional
            .iter()
            .position(|grant| {
                grant
                    .as_document()
                    .unwrap()
                    .get_document("resource")
                    .unwrap()
                    .get_str("collection")
                    .unwrap()
                    == COLD_POOL_RETIREMENTS
            })
            .unwrap();
        let cold = optional.remove(index).as_document().unwrap().clone();
        assert_eq!(
            cold,
            doc! {"resource":{"db":"cma","collection":COLD_POOL_RETIREMENTS},
            "actions":["find","insert","update"]},
        );
        let status = |grants: &[Bson]| {
            doc! {"authInfo":{"authenticatedUsers":[{"user":"runtime","db":"cma"}],
            "authenticatedUserPrivileges":grants.to_vec()}}
        };
        assert!(validate(&status(&optional), "cma").is_ok());
        let mut exact = optional;
        exact.push(cold.clone().into());
        assert!(validate(&status(&exact), "cma").is_ok());
        for actions in [
            vec!["find", "update"],
            vec!["find", "insert", "update", "remove"],
        ] {
            let mut invalid = cold.clone();
            invalid.insert("actions", actions);
            *exact.last_mut().unwrap() = invalid.into();
            assert!(validate(&status(&exact), "cma").is_err());
        }
    }
}

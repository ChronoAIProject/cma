use super::*;

use crate::store::legacy_schema::NATIVE_COLD_POOL_RETIREMENTS as COLD_POOL_RETIREMENTS;

pub(crate) fn role(database: &str) -> Document {
    role_with_index_operation(database, &[], false, true)
}

pub(super) fn required_role(database: &str) -> Document {
    role_with_index_operation(database, &[], false, false)
}

// MongoDB change-stream collection watches require both find and changeStream.
const NOTIFICATION_ITEM_ACTIONS: &[&str] = &[
    "find",
    "insert",
    "update",
    "remove",
    "createCollection",
    "createIndex",
    "listIndexes",
    "collMod",
    "changeStream",
];

pub(super) fn actions_for(collection: &str) -> &'static [&'static str] {
    match collection {
        // Startup reads completion receipts. The migration runner owns ledger writes.
        LIFECYCLE_MIGRATION_LEDGER => &["find"],
        super::super::legacy_answer::COLLECTION => &["find", "remove", "listIndexes"],
        COLD_POOL_RETIREMENTS => &["find", "insert", "update"],
        cma_notifications::rules::NOTIFICATION_ITEMS => NOTIFICATION_ITEM_ACTIONS,
        _ => ACTIONS,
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
    fn runtime_requires_read_only_lifecycle_migration_ledger_access() {
        let database = "fixture";
        let mut grants = role(database).get_array("privileges").unwrap().clone();
        let expected = Bson::Document(doc! {
            "resource": {"db": database, "collection": LIFECYCLE_MIGRATION_LEDGER},
            "actions": ["find"],
        });
        let status = |grants: &[Bson]| {
            doc! {"authInfo": {"authenticatedUsers": [{"user": "runtime", "db": database}],
            "authenticatedUserPrivileges": grants.to_vec()}}
        };
        let shared = |grants: &[Bson]| {
            cma_service_auth::mongodb_authority::verify_shared_schema(
                &status(grants),
                database,
                &required_role(database),
            )
        };

        assert!(validate(&status(&grants), database).is_ok());
        assert!(shared(&grants).is_ok());
        let index = grants.iter().position(|grant| *grant == expected).unwrap();
        grants.remove(index);
        assert!(validate(&status(&grants), database).is_err());
        assert!(shared(&grants).is_err());

        let mut writable = expected.as_document().unwrap().clone();
        writable.insert("actions", ["find", "update"]);
        grants.push(Bson::Document(writable));
        assert!(validate(&status(&grants), database).is_err());
    }

    #[test]
    fn only_notification_items_can_be_watched() {
        use cma_notifications::rules::{
            NOTIFICATION_COMMANDS, NOTIFICATION_ITEMS, NOTIFICATION_RECEIPTS,
            NOTIFICATION_USER_STATE,
        };

        let db = "fixture";
        let supplied = role(db);
        let mut grants = supplied.get_array("privileges").unwrap().clone();
        let collection = |grant: &Bson| -> Option<&'static str> {
            let name = grant
                .as_document()?
                .get_document("resource")
                .ok()?
                .get_str("collection")
                .ok()?;
            [
                NOTIFICATION_ITEMS,
                NOTIFICATION_COMMANDS,
                NOTIFICATION_RECEIPTS,
                NOTIFICATION_USER_STATE,
            ]
            .into_iter()
            .find(|candidate| *candidate == name)
        };
        let status = |grants: &[Bson]| {
            doc! {"authInfo": {"authenticatedUsers": [{"user": "runtime", "db": db}],
            "authenticatedUserPrivileges": grants.to_vec()}}
        };
        assert!(validate(&status(&grants), db).is_ok());
        let optional: Vec<_> = grants
            .iter()
            .filter(|grant| collection(grant).is_some())
            .collect();
        assert_eq!(optional.len(), 4);
        for grant in optional {
            let actions = grant.as_document().unwrap().get_array("actions").unwrap();
            assert!(actions.contains(&Bson::from("find")));
            assert_eq!(
                actions.contains(&Bson::from("changeStream")),
                collection(grant) == Some(NOTIFICATION_ITEMS)
            );
        }
        grants.retain(|grant| collection(grant).is_none());
        assert!(validate(&status(&grants), db).is_ok());
        grants.push(Bson::Document(doc! {
            "resource": {"db": db, "collection": NOTIFICATION_COMMANDS},
            "actions": ["changeStream"],
        }));
        assert!(validate(&status(&grants), db).is_err());
    }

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

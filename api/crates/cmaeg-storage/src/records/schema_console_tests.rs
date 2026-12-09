use super::*;

#[test]
fn runtime_privileges_are_exactly_collection_scoped() {
    let role = role("fixture", false);
    let privileges = role.get_array("privileges").unwrap().clone();
    let status = doc! {"authInfo":{"authenticatedUserPrivileges":privileges.clone()}};
    assert_eq!(runtime_grants(&status, "fixture"), Ok(()));
    assert_eq!(runtime_grants(&status, "other"), Err(StoreError::Invalid));
    let mut excess = privileges;
    excess[0]
        .as_document_mut()
        .unwrap()
        .get_array_mut("actions")
        .unwrap()
        .push("collMod".into());
    assert_eq!(
        runtime_grants(
            &doc! {"authInfo":{"authenticatedUserPrivileges":excess}},
            "fixture"
        ),
        Err(StoreError::Invalid)
    );
    assert_eq!(
        runtime_grants(
            &doc! {"authInfo":{"authenticatedUserPrivileges":[]}},
            "fixture"
        ),
        Err(StoreError::Invalid)
    );
}

fn status(grants: Vec<Document>) -> Document {
    doc! {"authInfo":{"authenticatedUsers":[{"user":"console-fixture","db":"fixture"}],
    "authenticatedUserPrivileges":grants}}
}

fn grant(collection: &str, actions: &[&str]) -> Document {
    doc! {"resource":{"db":"fixture","collection":collection},"actions":actions}
}

const REQUIRED: &[&str] = &["find", "insert", "update", "remove", "listIndexes"];

#[test]
fn shared_schema_accepts_effective_database_grants_without_changing_isolated_mode() {
    let mut actions = REQUIRED.to_vec();
    actions.extend(["createCollection", "createIndex", "collMod"]);
    let broad = status(vec![grant("", &actions)]);
    assert_eq!(
        runtime_grants_with_authority(&broad, "fixture", SharedSchemaPolicy::SharedSchema),
        Ok(())
    );
    assert_eq!(
        runtime_grants_with_authority(&broad, "fixture", SharedSchemaPolicy::Isolated),
        Err(StoreError::Invalid)
    );
    let scoped = status(vec![grant(COLLECTION, REQUIRED)]);
    for mode in [
        SharedSchemaPolicy::Isolated,
        SharedSchemaPolicy::SharedSchema,
    ] {
        assert_eq!(
            runtime_grants_with_authority(&scoped, "fixture", mode),
            Ok(())
        );
    }
}

#[test]
fn shared_schema_combines_effective_scopes_but_requires_every_console_action() {
    let split = status(vec![
        grant("", &["find", "insert", "update", "remove"]),
        grant(COLLECTION, &["listIndexes"]),
    ]);
    assert_eq!(
        runtime_grants_with_authority(&split, "fixture", SharedSchemaPolicy::SharedSchema),
        Ok(())
    );
    for missing in REQUIRED {
        let actions: Vec<_> = REQUIRED.iter().copied().filter(|a| a != missing).collect();
        let mut incomplete = status(vec![grant("", &actions)]);
        incomplete.get_document_mut("authInfo").unwrap().insert(
            "authenticatedUserRoles",
            vec![
                doc! {"role":"readWrite","db":"fixture"},
                doc! {"role":"dbAdmin","db":"fixture"},
            ],
        );
        assert_eq!(
            runtime_grants_with_authority(&incomplete, "fixture", SharedSchemaPolicy::SharedSchema,),
            Err(StoreError::Invalid),
            "missing {missing} must not be inferred from role names",
        );
    }
}

#[test]
fn shared_schema_refuses_foreign_global_and_unrelated_authority() {
    for resource in [
        doc! {"db":"other","collection":""},
        doc! {"db":"fixture","collection":"unrelated"},
        doc! {"db":"","collection":""},
        doc! {"anyResource":true},
        doc! {"cluster":true},
        doc! {"db":"fixture","collection":"","anyResource":true},
    ] {
        let invalid = status(vec![doc! {"resource":resource,"actions":REQUIRED}]);
        assert_eq!(
            runtime_grants_with_authority(&invalid, "fixture", SharedSchemaPolicy::SharedSchema),
            Err(StoreError::Invalid)
        );
    }
    // A sufficient grant cannot hide an additional foreign database grant.
    let foreign = status(vec![
        grant("", REQUIRED),
        doc! {"resource":{"db":"other","collection":""},"actions":["find"]},
    ]);
    assert_eq!(
        runtime_grants_with_authority(&foreign, "fixture", SharedSchemaPolicy::SharedSchema),
        Err(StoreError::Invalid)
    );
}

#[test]
fn shared_schema_refuses_missing_ambiguous_or_malformed_privilege_evidence() {
    for users in [vec![], vec![doc! {"user":"a"}, doc! {"user":"b"}]] {
        let mut invalid = status(vec![grant("", REQUIRED)]);
        invalid
            .get_document_mut("authInfo")
            .unwrap()
            .insert("authenticatedUsers", users);
        assert_eq!(
            runtime_grants_with_authority(&invalid, "fixture", SharedSchemaPolicy::SharedSchema),
            Err(StoreError::Invalid)
        );
    }
    for invalid in [
        doc! {},
        doc! {"authInfo":{"authenticatedUsers":[{"user":"a"}]}},
        status(vec![]),
        status(vec![
            doc! {"resource":{"db":"fixture","collection":""},"actions":"find"},
        ]),
        status(vec![
            doc! {"resource":{"db":"fixture","collection":""},"actions":["find",1]},
        ]),
    ] {
        assert_eq!(
            runtime_grants_with_authority(&invalid, "fixture", SharedSchemaPolicy::SharedSchema),
            Err(StoreError::Invalid)
        );
    }
}

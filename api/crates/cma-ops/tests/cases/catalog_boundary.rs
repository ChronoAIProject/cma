use cma_ops::catalog_export_authority::{role, validate};
use mongodb::bson::{doc, Bson, Document};

fn status(grants: Vec<Bson>) -> Document {
    doc! {"authInfo": {
        "authenticatedUsers": [{"user": "reader"}],
        "authenticatedUserPrivileges": grants,
    }}
}

#[test]
fn catalog_export_accepts_only_its_read_grants() {
    let scope = ["backups", "schedules"];
    let role_doc = doc! {
        "createRole": "cma_home_backup_catalog_reader",
        "privileges": [
            {"resource": {"db": "fixture", "collection": "backups"}, "actions": ["find", "listIndexes"]},
            {"resource": {"db": "fixture", "collection": "schedules"}, "actions": ["find", "listIndexes"]},
            {"resource": {"db": "fixture", "collection": ""}, "actions": ["listCollections"]},
        ],
        "roles": [],
    };
    assert_eq!(role("fixture", &scope), role_doc);

    let grants = role_doc.get_array("privileges").unwrap().clone();
    assert_eq!(validate(&status(grants.clone()), "fixture", &scope), Ok(()));
    assert_eq!(
        validate(&status(vec![]), "fixture", &scope),
        Err("catalog_export_authority_refused")
    );
    for (database, collection, action) in [
        ("fixture", "backups", "insert"),
        ("fixture", "backups", "listCollections"),
        ("fixture", "Backups", "find"),
        ("fixture", "other", "listIndexes"),
        ("fixture", "", "find"),
        ("other", "backups", "find"),
    ] {
        let mut elevated = grants.clone();
        elevated.push(Bson::Document(doc! {
            "resource": {"db": database, "collection": collection},
            "actions": [action],
        }));
        assert_eq!(
            validate(&status(elevated), "fixture", &scope),
            Err("catalog_export_authority_refused"),
            "{database}/{collection}/{action}"
        );
    }
}

use cma_kit_mongo::isolation::isolated_grants;
use mongodb::bson::{doc, Bson, Document};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
};

fn authority(users: Bson, grants: Vec<Bson>) -> Document {
    doc! {"authInfo":{"authenticatedUsers":users,"authenticatedUserPrivileges":grants}}
}

fn grant(collection: &str, actions: Vec<Bson>) -> Bson {
    doc! {"resource":{"db":"fixture","collection":collection},"actions":actions}.into()
}

fn read_grants(
    status: &Document,
    calls: &RefCell<Vec<String>>,
) -> Option<BTreeMap<String, BTreeSet<String>>> {
    isolated_grants(
        status,
        "fixture",
        |entry| {
            calls.borrow_mut().push("exception".into());
            entry.get_bool("approved").ok() == Some(true)
        },
        |collection| {
            calls.borrow_mut().push(format!("collection:{collection}"));
            matches!(collection, "rows" | "")
        },
        |collection, action| {
            calls
                .borrow_mut()
                .push(format!("action:{collection}:{action}"));
            matches!(
                (collection, action),
                ("rows", "find" | "listIndexes") | ("", "listCollections")
            )
        },
    )
}

#[test]
fn isolated_grants_project_only_admitted_collections() {
    let calls = RefCell::new(Vec::new());
    let one: Bson = vec![Bson::Document(doc! {"user":"reader"})].into();
    let ranges = vec![
        doc! {"approved":true}.into(),
        grant(
            "rows",
            vec!["find".into(), "listIndexes".into(), "find".into()],
        ),
        grant("", vec!["listCollections".into()]),
    ];
    let status = authority(one.clone(), ranges.clone());
    let expected = BTreeMap::from([
        (
            "rows".to_owned(),
            BTreeSet::from(["find".to_owned(), "listIndexes".to_owned()]),
        ),
        (
            String::new(),
            BTreeSet::from(["listCollections".to_owned()]),
        ),
    ]);
    assert_eq!(read_grants(&status, &calls), Some(expected));
    assert_eq!(
        calls.take(),
        [
            "exception",
            "exception",
            "collection:rows",
            "action:rows:find",
            "action:rows:listIndexes",
            "action:rows:find",
            "exception",
            "collection:",
            "action::listCollections",
        ],
    );

    for users in [
        Bson::Null,
        Bson::Array(Vec::new()),
        vec![doc! {"user":"a"}, doc! {"user":"b"}].into(),
    ] {
        assert_eq!(read_grants(&authority(users, ranges.clone()), &calls), None);
        assert!(calls.take().is_empty());
    }
    for resource in [
        doc! {"db":"foreign","collection":"rows"},
        doc! {"db":"fixture","collection":"rows","extra":true},
        doc! {"db":"fixture","other":"rows"},
        doc! {"db":"fixture","collection":1},
    ] {
        let entry = doc! {"resource":resource,"actions":["find"]}.into();
        assert_eq!(
            read_grants(&authority(one.clone(), vec![entry]), &calls),
            None
        );
        assert_eq!(calls.take(), ["exception"]);
    }
    assert_eq!(
        read_grants(
            &authority(one.clone(), vec![grant("other", vec!["find".into()])]),
            &calls
        ),
        None,
    );
    assert_eq!(calls.take(), ["exception", "collection:other"]);

    for (refused, expected_calls) in [
        (
            "insert".into(),
            vec![
                "exception",
                "collection:rows",
                "action:rows:find",
                "action:rows:insert",
            ],
        ),
        (
            Bson::Int32(4),
            vec!["exception", "collection:rows", "action:rows:find"],
        ),
    ] {
        let status = authority(
            one.clone(),
            vec![
                grant("rows", vec!["find".into(), refused]),
                grant("", vec!["listCollections".into()]),
            ],
        );
        assert_eq!(read_grants(&status, &calls), None);
        assert_eq!(calls.take(), expected_calls);
    }
}

#[test]
fn index_operation_targets_require_nonempty_allowed_collections() {
    use cma_kit_mongo::isolation::index_operation_targets_admitted;

    let allowed = ["fixture_rows", "fixture_history", "fixture_ledger"];
    for (targets, expected) in [
        (["fixture_rows", "fixture_history"].as_slice(), true),
        (["fixture_rows", "fixture_rows"].as_slice(), true),
        ([].as_slice(), false),
        (["fixture_rows", "foreign"].as_slice(), false),
        (["FIXTURE_ROWS"].as_slice(), false),
        (["fixture_rows", "fixture_ledger"].as_slice(), false),
        (["fixture_ledger"].as_slice(), false),
    ] {
        assert_eq!(
            index_operation_targets_admitted(targets, &allowed, "fixture_ledger"),
            expected,
            "{targets:?}"
        );
    }
    assert!(!index_operation_targets_admitted(
        &["fixture_rows"],
        &[],
        "fixture_ledger",
    ));
}

#[tokio::test]
async fn bounded_index_authority_query_preserves_wire_shape_and_refusal() {
    use super::topology_query::start_peer;
    use cma_kit_mongo::isolation::read_index_operation_authority;
    use mongodb::{error::ErrorKind, options::ClientOptions, Client};
    use std::time::Duration;

    let privileges = doc! {"ok": 1, "authInfo": {
        "authenticatedUsers": [{"user": "fixture"}],
        "authenticatedUserPrivileges": [{
            "resource": {"db": "authority_fixture", "collection": "rows"},
            "actions": ["createIndex"],
        }],
    }};
    let refusal = doc! {
        "ok": 0,
        "code": 13_i32,
        "codeName": "Unauthorized",
        "errmsg": "fixture authority refused",
    };
    let (address, mut observed, peer) = start_peer([privileges.clone(), refusal]).await;
    let mut options = ClientOptions::parse(format!("mongodb://{address}/?directConnection=true"))
        .await
        .unwrap();
    options.server_selection_timeout = Some(Duration::from_secs(3));
    let database = Client::with_options(options)
        .unwrap()
        .database("authority_fixture");

    assert_eq!(
        read_index_operation_authority(&database).await.unwrap(),
        privileges
    );
    let error = read_index_operation_authority(&database).await.unwrap_err();
    match error.kind.as_ref() {
        ErrorKind::Command(error) => {
            assert_eq!(error.code, 13);
            assert_eq!(error.message, "fixture authority refused");
        }
        other => panic!("expected original command refusal, got {other:?}"),
    }

    for _ in 0..2 {
        let mut command = observed.try_recv().unwrap();
        for field in ["$readPreference", "lsid"] {
            command.remove(field);
        }
        assert_eq!(
            command.keys().next().map(String::as_str),
            Some("connectionStatus")
        );
        assert_eq!(
            command,
            doc! {
                "connectionStatus": 1_i32,
                "showPrivileges": true,
                "maxTimeMS": 5_000_i32,
                "$db": "authority_fixture",
            }
        );
    }
    assert!(observed.try_recv().is_err());
    peer.abort();
    assert!(peer.await.unwrap_err().is_cancelled());
}

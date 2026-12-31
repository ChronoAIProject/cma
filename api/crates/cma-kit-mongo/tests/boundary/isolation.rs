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

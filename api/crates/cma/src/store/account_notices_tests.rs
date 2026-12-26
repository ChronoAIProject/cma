use super::*;
use mongodb::bson::deserialize_from_document;

fn stored() -> Document {
    doc! {
        "_id":"0b9d6f3e-5a1c-4f7e-9d2b-6c8a1e4f7a90",
        "document_schema_version":1_i64,
        "subject":"person-a",
        "subject_hash":subject_hash(&SubjectId::new("person-a")),
        "disabled_at":"2026-12-24T08:00:00Z",
        "received_at":"2026-12-24T08:00:02Z",
        "due_at":"2026-12-24T08:00:02Z",
        "state":"pending",
        "expire_at":DateTime::from_millis(1_798_704_002_000),
    }
}

fn due(row: Document) -> Option<DueAccountNotice> {
    deserialize_from_document::<Row>(row)
        .ok()
        .and_then(Row::due)
}

#[test]
fn a_stored_notice_is_acted_on_only_when_it_is_whole() {
    let notice = due(stored()).unwrap();
    assert_eq!(
        notice.notice.notice_id,
        "0b9d6f3e-5a1c-4f7e-9d2b-6c8a1e4f7a90"
    );
    assert_eq!(notice.notice.subject, SubjectId::new("person-a"));
    assert_eq!(notice.notice.disabled_at, "2026-12-24T08:00:00Z");
    assert_eq!(notice.received_at, "2026-12-24T08:00:02Z");

    let changed = |field: &str, value: Bson| {
        let mut row = stored();
        row.insert(field, value);
        due(row)
    };
    assert_eq!(changed("document_schema_version", 2_i64.into()), None);
    assert_eq!(changed("state", "finished".into()), None);
    // The person it names is not the one its hash was taken from.
    assert_eq!(changed("subject", "person-b".into()), None);
    for stamp in ["disabled_at", "received_at", "due_at"] {
        assert_eq!(changed(stamp, "2026-12-24 08:00".into()), None, "{stamp}");
        assert_eq!(
            changed(stamp, "2026-12-24T08:00:00.5Z".into()),
            None,
            "{stamp}"
        );
    }
    assert_eq!(changed("note", "unexpected".into()), None);
    // A finished notice has forgotten its person.
    let mut finished = stored();
    finished.remove("subject");
    finished.insert("state", "finished");
    assert!(deserialize_from_document::<Row>(finished.clone()).is_ok());
    assert_eq!(due(finished), None);
}

#[test]
fn a_notice_is_founded_once_and_a_repeat_changes_nothing() {
    let notice = AccountDisableNotice {
        notice_id: "0b9d6f3e-5a1c-4f7e-9d2b-6c8a1e4f7a90".into(),
        subject: SubjectId::new("$person"),
        disabled_at: "2026-12-24T08:00:00Z".into(),
    };
    let stages = founded(&notice);
    assert_eq!(stages.len(), 1);
    let set = stages[0].get_document("$set").unwrap();
    let mut fields: Vec<_> = set.keys().map(String::as_str).collect();
    fields.sort_unstable();
    let whole = stored();
    let mut expected: Vec<_> = whole
        .keys()
        .map(String::as_str)
        .filter(|key| *key != "_id")
        .collect();
    expected.sort_unstable();
    assert_eq!(fields, expected);
    // Every field is written only to a document that has no version yet.
    let new = doc! {"$eq":[{"$type":"$document_schema_version"},"missing"]};
    for (field, value) in set {
        let cond = value.as_document().unwrap().get_array("$cond").unwrap();
        assert_eq!(cond[0].as_document(), Some(&new), "{field}");
    }
    // What the source sent is data, never a path into the document.
    let subject = set
        .get_document("subject")
        .unwrap()
        .get_array("$cond")
        .unwrap();
    assert_eq!(subject[1].as_document(), Some(&doc! {"$literal":"$person"}));
    assert_eq!(
        subject[2].as_document(),
        Some(&doc! {"$ifNull":["$subject","$$REMOVE"]})
    );
}

#[test]
fn serving_needs_every_action_on_the_collection() {
    let status = |collection: &str, actions: &[&str]| {
        doc! {"authInfo":{"authenticatedUsers":[{"user":"fixture","db":"fixture"}],
        "authenticatedUserPrivileges":[
            {"resource":{"db":"fixture","collection":collection},"actions":actions.to_vec()}]}}
    };
    assert!(authorized(&status(COLLECTION, &ACTIONS), "fixture").is_ok());
    assert!(authorized(&status("", &ACTIONS), "fixture").is_ok());
    for missing in ACTIONS {
        let held: Vec<_> = ACTIONS
            .into_iter()
            .filter(|action| *action != missing)
            .collect();
        assert!(
            authorized(&status(COLLECTION, &held), "fixture").is_err(),
            "{missing}"
        );
    }
    assert!(authorized(&status("guild_launch_grants", &ACTIONS), "fixture").is_err());
    assert!(authorized(&doc! {"authInfo":{"authenticatedUsers":[]}}, "fixture").is_err());
}

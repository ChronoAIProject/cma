use super::*;
use mongodb::bson::DateTime;

fn record(request: Document) -> Document {
    doc! {
        "owner": "owner", "created_at": DateTime::from_millis(1_234),
        "input": {"request": request},
    }
}

fn read(record: &Document) -> Option<(i64, Option<bool>, Option<bool>)> {
    admission(record, "owner")
        .map(|value| (value.admitted_at_ms, value.desktop, value.machine_included))
}

#[test]
fn stored_flags_are_reported_only_when_both_are_booleans() {
    for (request, desktop, machine_included) in [
        (doc! {}, Some(false), Some(false)),
        (doc! {"desktop": true}, Some(true), Some(false)),
        (
            doc! {"desktop": false, "machine_included": true},
            Some(false),
            Some(true),
        ),
        (
            doc! {"desktop": 1_i32, "machine_included": true},
            None,
            None,
        ),
        (
            doc! {"desktop": true, "machine_included": Bson::Null},
            None,
            None,
        ),
    ] {
        assert_eq!(
            read(&record(request)),
            Some((1_234, desktop, machine_included))
        );
    }
}

#[test]
fn an_admission_needs_its_owner_and_stored_time() {
    let stored = record(doc! {"desktop": true});
    assert_eq!(admission(&stored, "another"), None);
    let mut unowned = stored.clone();
    unowned.insert("owner", 1_i32);
    assert_eq!(read(&unowned), None);
    let mut undated = stored.clone();
    undated.insert("created_at", 1_234_i64);
    assert_eq!(read(&undated), None);
    for input in [Bson::Null, Bson::Document(doc! {"request": "text"})] {
        let mut plain = stored.clone();
        plain.insert("input", input);
        assert_eq!(read(&plain), Some((1_234, None, None)));
    }
}

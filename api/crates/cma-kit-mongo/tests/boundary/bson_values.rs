use bson::{doc, Bson};
use cma_kit_mongo::{read_record, record_bson, require_version};
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Record {
    revision: u64,
}

#[test]
fn a_stored_version_counts_in_both_integer_widths() {
    for version in [Bson::Int32(3), Bson::Int64(3)] {
        let row = doc! {"document_schema_version": version};
        assert_eq!(require_version(&row, 3), Ok(()));
        assert!(require_version(&row, 4).is_err());
    }
    let beyond_int32 = i64::from(i32::MAX) + 1;
    let row = doc! {"document_schema_version": beyond_int32};
    assert_eq!(require_version(&row, beyond_int32), Ok(()));

    for (version, shown) in [
        (Bson::Int32(2), "2"),
        (Bson::Int64(4), "4"),
        // A stored double is refused although it reads like the expected version.
        (Bson::Double(3.0), "3"),
        (Bson::String("3".into()), "\"3\""),
        (Bson::Null, "null"),
    ] {
        assert_eq!(
            require_version(&doc! {"document_schema_version": version}, 3),
            Err(format!("unsupported document schema version {shown}"))
        );
    }
    assert_eq!(
        require_version(&doc! {"schema_version": 3}, 3),
        Err("stored document has no schema version".into())
    );
}

#[test]
fn a_stored_record_needs_its_exact_version_and_aggregate() {
    let record = Record { revision: 7 };
    let stored = record_bson(&record).unwrap();
    let row = doc! {"document_schema_version": 3, "record": stored};
    assert_eq!(read_record::<Record>(&row, 3), Ok(record));

    // Another version is refused before the record is looked at.
    assert_eq!(
        read_record::<Record>(&doc! {"document_schema_version": 2, "record": "damaged"}, 3),
        Err("unsupported document schema version 2".into())
    );
    assert_eq!(
        read_record::<Record>(&doc! {"document_schema_version": 2}, 3),
        Err("unsupported document schema version 2".into())
    );
    assert_eq!(
        read_record::<Record>(&doc! {"document_schema_version": 3}, 3),
        Err("stored document has no aggregate record".into())
    );

    // The driver reports a record that does not decode in its own words.
    let damaged = doc! {"revision": 7, "owner": "other"};
    let refusal = bson::deserialize_from_bson::<Record>(damaged.clone().into())
        .unwrap_err()
        .to_string();
    assert_eq!(
        read_record::<Record>(&doc! {"document_schema_version": 3, "record": damaged}, 3),
        Err(refusal)
    );
}

/// One value of every BSON type. Where the type can carry a number or a text, it reads like 3.
fn values_that_read_like_three() -> Vec<Bson> {
    let text = || String::from("3");
    // The driver offers no constructor for this old type, so it is read from a stored document.
    let mut stored = vec![26, 0, 0, 0, 0x0c, b'v', 0, 2, 0, 0, 0, b'n', 0];
    stored.extend([3; 12]);
    stored.push(0);
    let mut pointer = bson::Document::from_reader(stored.as_slice()).unwrap();
    vec![
        Bson::Double(3.0),
        Bson::String(text()),
        Bson::Array(vec![Bson::Int32(3)]),
        Bson::Document(doc! {"version": 3}),
        Bson::Boolean(true),
        Bson::Null,
        Bson::RegularExpression(bson::Regex {
            pattern: text().try_into().unwrap(),
            options: String::new().try_into().unwrap(),
        }),
        Bson::JavaScriptCode(text()),
        Bson::JavaScriptCodeWithScope(bson::JavaScriptCodeWithScope {
            code: text(),
            scope: doc! {},
        }),
        Bson::Int32(3),
        Bson::Int64(3),
        Bson::Timestamp(bson::Timestamp {
            time: 3,
            increment: 0,
        }),
        Bson::Binary(bson::Binary {
            subtype: bson::spec::BinarySubtype::Generic,
            bytes: vec![3],
        }),
        Bson::ObjectId(bson::oid::ObjectId::from_bytes([3; 12])),
        Bson::DateTime(bson::DateTime::from_millis(3)),
        Bson::Symbol(text()),
        Bson::Decimal128("3".parse().unwrap()),
        Bson::Undefined,
        Bson::MaxKey,
        Bson::MinKey,
        pointer.remove("v").unwrap(),
    ]
}

/// A new BSON type does not compile until somebody decides here whether it is a version.
fn is_a_version(value: &Bson) -> bool {
    match value {
        Bson::Int32(_) | Bson::Int64(_) => true,
        Bson::Double(_)
        | Bson::String(_)
        | Bson::Array(_)
        | Bson::Document(_)
        | Bson::Boolean(_)
        | Bson::Null
        | Bson::RegularExpression(_)
        | Bson::JavaScriptCode(_)
        | Bson::JavaScriptCodeWithScope(_)
        | Bson::Timestamp(_)
        | Bson::Binary(_)
        | Bson::ObjectId(_)
        | Bson::DateTime(_)
        | Bson::Symbol(_)
        | Bson::Decimal128(_)
        | Bson::Undefined
        | Bson::MaxKey
        | Bson::MinKey
        | Bson::DbPointer(_) => false,
    }
}

#[test]
fn only_the_two_bson_integers_are_a_stored_version() {
    let values = values_that_read_like_three();
    let types: std::collections::BTreeSet<_> = values
        .iter()
        .map(|value| value.element_type() as u8)
        .collect();
    assert_eq!((values.len(), types.len()), (21, 21));
    for value in values {
        let row = doc! {"document_schema_version": value.clone()};
        let refusal = Err(format!("unsupported document schema version {value}"));
        let expected = if is_a_version(&value) {
            Ok(())
        } else {
            refusal.clone()
        };
        assert_eq!(require_version(&row, 3), expected, "{value:?}");
        // No type is accepted for another number, and the refusal shows the stored value.
        assert_eq!(require_version(&row, 4), refusal, "{value:?}");
    }
    assert_eq!(
        require_version(&doc! {}, 3),
        Err("stored document has no schema version".into())
    );
}

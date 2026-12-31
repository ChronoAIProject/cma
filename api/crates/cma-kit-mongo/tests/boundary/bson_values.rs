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

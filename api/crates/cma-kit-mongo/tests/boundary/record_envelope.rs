use bson::{doc, Bson};
use cma_kit_mongo::{read_record, record_bson, require_version, signed, unsigned};
use serde::{Deserialize, Serialize};

#[derive(Debug, PartialEq, Deserialize, Serialize)]
struct Record {
    field: String,
    count: i64,
}

#[test]
fn record_envelope_keeps_version_and_error_precedence() {
    let record = Record {
        field: " Mixed ".into(),
        count: 7,
    };
    assert_eq!(
        record_bson(&record).unwrap(),
        Bson::Document(doc! {"field":" Mixed ", "count":7_i64})
    );
    for version in [Bson::Int32(3), Bson::Int64(3)] {
        let row = doc! {"document_schema_version":version, "record":{"field":" Mixed ", "count":7_i64}, "extra":true};
        assert_eq!(require_version(&row, 3), Ok(()));
        assert_eq!(read_record::<Record>(&row, 3).unwrap(), record);
    }
    for row in [
        doc! {},
        doc! {"record":{"field":"no version","count":7_i64}},
    ] {
        assert_eq!(
            require_version(&row, 3),
            Err("stored document has no schema version".into())
        );
        assert_eq!(
            read_record::<Record>(&row, 3),
            Err("stored document has no schema version".into())
        );
    }
    for value in [
        Bson::Int32(2),
        Bson::Int64(4),
        Bson::Double(3.0),
        Bson::String("3".into()),
        Bson::Null,
    ] {
        let row = doc! {"document_schema_version":value.clone(), "record":false};
        let refusal = format!("unsupported document schema version {value}");
        assert_eq!(require_version(&row, 3), Err(refusal.clone()));
        assert_eq!(read_record::<Record>(&row, 3), Err(refusal));
    }
    let row = doc! {"document_schema_version":3_i64};
    assert_eq!(
        read_record::<Record>(&row, 3),
        Err("stored document has no aggregate record".into())
    );
    let malformed = Bson::Document(doc! {"count":7_i64});
    let row = doc! {"document_schema_version":3_i32, "record":malformed.clone()};
    assert_eq!(
        read_record::<Record>(&row, 3),
        Err(bson::deserialize_from_bson::<Record>(malformed)
            .unwrap_err()
            .to_string())
    );
    assert_eq!(
        signed(i64::MAX as u64 + 1, "fence"),
        Err("fence exceeds the BSON integer range".into())
    );
    assert_eq!(
        unsigned(-1, "revision"),
        Err("revision must not be negative".into())
    );
}

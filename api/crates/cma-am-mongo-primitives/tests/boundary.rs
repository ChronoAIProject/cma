use bson::{doc, Bson};
use cma_am_mongo_primitives::{
    majority_collection, read_record, record_bson, require_version, signed,
    transactions::{commit_with, CommitFailure, CommitOperation, CommitResolution},
    unsigned,
};
use mongodb::{
    options::{
        Acknowledgment, ClientOptions, DatabaseOptions, ReadConcern, ReadConcernLevel,
        ReadPreference, SelectionCriteria, WriteConcern,
    },
    Client,
};
use serde::{Deserialize, Serialize, Serializer};
use std::{cell::Cell, collections::VecDeque, time::Duration};

#[path = "boundary/topology_query.rs"]
mod topology_query;
#[path = "boundary/transaction_commit.rs"]
mod transaction_commit;

#[derive(Debug, PartialEq, Deserialize, Serialize)]
struct EnvelopeRecord {
    field: String,
    count: i64,
}

#[test]
fn record_envelope_keeps_version_and_error_precedence() {
    let record = EnvelopeRecord {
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
        assert_eq!(read_record::<EnvelopeRecord>(&row, 3).unwrap(), record);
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
            read_record::<EnvelopeRecord>(&row, 3),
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
        assert_eq!(read_record::<EnvelopeRecord>(&row, 3), Err(refusal));
    }
    let row = doc! {"document_schema_version":3_i64};
    assert_eq!(
        read_record::<EnvelopeRecord>(&row, 3),
        Err("stored document has no aggregate record".into())
    );
    let malformed = Bson::Document(doc! {"count":7_i64});
    let row = doc! {"document_schema_version":3_i32, "record":malformed.clone()};
    assert_eq!(
        read_record::<EnvelopeRecord>(&row, 3),
        Err(bson::deserialize_from_bson::<EnvelopeRecord>(malformed)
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

#[test]
fn integer_bounds_and_errors() {
    for (value, expected) in [
        (0, Some(0)),
        (32_768, Some(32_768)),
        (9_223_372_036_854_775_807, Some(9_223_372_036_854_775_807)),
        (9_223_372_036_854_775_808, None),
        (18_446_744_073_709_551_615, None),
    ] {
        assert_eq!(
            signed(value, " Revision "),
            expected.ok_or_else(|| " Revision  exceeds the BSON integer range".to_string())
        );
    }
    for (value, expected) in [
        (-9_223_372_036_854_775_808, None),
        (-1, None),
        (0, Some(0)),
        (16_777_219, Some(16_777_219)),
        (9_223_372_036_854_775_807, Some(9_223_372_036_854_775_807)),
    ] {
        assert_eq!(
            unsigned(value, " Fence "),
            expected.ok_or_else(|| " Fence  must not be negative".to_string())
        );
    }
}

#[derive(Serialize)]
struct Record<'a> {
    #[serde(rename = "literalKey")]
    key: &'a str,
    version: i64,
    optional: Option<i32>,
    enabled: bool,
}

struct InvalidRecord(&'static str);

impl Serialize for InvalidRecord {
    fn serialize<S: Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
        Err(serde::ser::Error::custom(self.0))
    }
}

struct CountedRecord<'a, T> {
    value: &'a T,
    calls: &'a Cell<usize>,
}

impl<T: Serialize> Serialize for CountedRecord<'_, T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.calls.set(self.calls.get() + 1);
        self.value.serialize(serializer)
    }
}

#[test]
fn serialization_preserves_shape_and_driver_error() {
    for optional in [None, Some(7)] {
        let record = Record {
            key: " Mixed ",
            version: 14,
            optional,
            enabled: false,
        };
        let actual = record_bson(&record).unwrap();
        assert_eq!(
            actual,
            Bson::Document(doc! {
                "literalKey": " Mixed ", "version": 14_i64,
                "optional": optional.map_or(Bson::Null, Bson::Int32),
                "enabled": false,
            }),
        );
        assert_eq!(
            actual
                .as_document()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["literalKey", "version", "optional", "enabled"]
        );
    }
    assert_eq!(record_bson(&-19_i64), Ok(Bson::Int64(-19)));
    assert_eq!(
        record_bson(&[7_i32, -3]),
        Ok(Bson::Array(vec![Bson::Int32(7), Bson::Int32(-3)]))
    );
    let calls = Cell::new(0);
    let receipt = doc! { " Receipt ": { "wire": 4_294_967_308_i64, "proof": [7_i32, -3] } };
    let boxed = Box::new(CountedRecord {
        value: &receipt,
        calls: &calls,
    });
    let expected = Bson::Document(receipt.clone());
    assert_eq!(record_bson(&boxed), Ok(expected.clone()));
    assert_eq!(calls.replace(0), 1, "serialize the boxed value once");
    assert_eq!(record_bson(boxed.as_ref()), Ok(expected));
    assert_eq!(calls.replace(0), 1, "serialize the borrowed value once");
    assert_eq!(
        record_bson(&Some(" Held β ")),
        Ok(Bson::String(" Held β ".into()))
    );
    assert_eq!(record_bson(&Option::<&str>::None), Ok(Bson::Null));
    for message in ["synthetic serialization refusal", "  Synthetic refusal β  "] {
        let invalid = InvalidRecord(message);
        let expected = bson::serialize_to_bson(&invalid).unwrap_err().to_string();
        assert!(expected.contains(message));
        let boxed = Box::new(CountedRecord {
            value: &invalid,
            calls: &calls,
        });
        assert_eq!(record_bson(&boxed), Err(expected.clone()));
        assert_eq!(calls.replace(0), 1, "serialize a failing boxed value once");
        assert_eq!(record_bson(boxed.as_ref()), Err(expected));
        assert_eq!(
            calls.replace(0),
            1,
            "serialize a failing borrowed value once"
        );
    }
}

#[tokio::test]
async fn majority_collection_overrides_read_and_write_concerns() {
    let options = ClientOptions::builder()
        .default_database("majority_client_fixture".to_owned())
        .selection_criteria(SelectionCriteria::ReadPreference(ReadPreference::Primary))
        .build();
    let client = Client::with_options(options).unwrap();
    let selection = SelectionCriteria::ReadPreference(ReadPreference::SecondaryPreferred {
        options: Default::default(),
    });
    let database = client.database_with_options(
        "fixture",
        DatabaseOptions::builder()
            .read_concern(ReadConcern::local())
            .write_concern(
                WriteConcern::builder()
                    .w(Acknowledgment::Nodes(1))
                    .journal(true)
                    .w_timeout(Duration::from_secs(23))
                    .build(),
            )
            .selection_criteria(selection.clone())
            .build(),
    );
    for name in [" Authority ", " authority "] {
        let majority = majority_collection::<Record<'static>>(&database, name);
        assert_eq!(majority.name(), name);
        assert_eq!(majority.namespace().db, "fixture");
        let client_default = majority.client().default_database();
        assert_eq!(
            client_default.as_ref().map(mongodb::Database::name),
            Some("majority_client_fixture")
        );
        assert_eq!(
            majority.read_concern().map(|c| &c.level),
            Some(&ReadConcernLevel::Majority)
        );
        let write = majority.write_concern().unwrap();
        assert_eq!(write.w, Some(Acknowledgment::Majority));
        assert_eq!(write.journal, None);
        assert_eq!(write.w_timeout, None);
        assert_eq!(majority.selection_criteria(), Some(&selection));
    }

    let database = client.database("fixture");
    let inherited = majority_collection::<Record<'static>>(&database, "Inherited");
    assert_eq!(
        inherited.selection_criteria(),
        Some(&SelectionCriteria::ReadPreference(ReadPreference::Primary))
    );
}

struct CommitSequence {
    attempts: usize,
    outcomes: VecDeque<Result<(), CommitFailure<&'static str>>>,
}
impl CommitOperation for CommitSequence {
    type Error = &'static str;

    async fn commit(&mut self) -> Result<(), CommitFailure<Self::Error>> {
        self.attempts += 1;
        self.outcomes.pop_front().expect("too many commit attempts")
    }
}
async fn sequence(
    outcomes: Vec<Result<(), CommitFailure<&'static str>>>,
) -> (CommitResolution<&'static str>, usize) {
    let mut sequence = CommitSequence {
        attempts: 0,
        outcomes: outcomes.into(),
    };
    let result = commit_with(&mut sequence).await;
    (result, sequence.attempts)
}

#[tokio::test]
async fn commit_reuses_one_operation_and_preserves_uncertainty() {
    use CommitFailure::{Failed, Transient, Unknown};

    for count in 0..5 {
        let mut outcomes = (0..count)
            .map(|_| Err(Unknown("unknown")))
            .collect::<Vec<_>>();
        outcomes.push(Ok(()));
        let (result, attempts) = sequence(outcomes).await;
        assert!(matches!(result, CommitResolution::Committed));
        assert_eq!(attempts, count + 1);
    }
    let (result, attempts) = sequence(vec![Err(Transient("aborted"))]).await;
    assert!(matches!(result, CommitResolution::Retry("aborted")));
    assert_eq!(attempts, 1);
    let (result, attempts) = sequence(vec![Err(Failed("refused"))]).await;
    assert!(matches!(result, CommitResolution::Failed("refused")));
    assert_eq!(attempts, 1);
    for count in 1..5 {
        for last in [Transient("later transient"), Failed("later failure")] {
            let mut outcomes = (0..count)
                .map(|_| Err(Unknown("unknown")))
                .collect::<Vec<_>>();
            let expected = match &last {
                Transient(value) | Failed(value) | Unknown(value) => *value,
            };
            outcomes.push(Err(last));
            let (result, attempts) = sequence(outcomes).await;
            assert!(matches!(result, CommitResolution::Unknown(value) if value == expected));
            assert_eq!(attempts, count + 1);
        }
    }
    let (result, attempts) = sequence(vec![
        Err(Unknown("first")),
        Err(Unknown("second")),
        Err(Unknown("third")),
        Err(Unknown("fourth")),
        Err(Unknown("fifth")),
        Ok(()),
    ])
    .await;
    assert!(matches!(result, CommitResolution::Unknown("fifth")));
    assert_eq!(attempts, 5);
}

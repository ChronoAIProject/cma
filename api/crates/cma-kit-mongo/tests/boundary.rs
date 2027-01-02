use bson::{doc, Bson};
use cma_kit_mongo::{
    integer::{signed_value, unsigned_value},
    majority_collection, record_bson, signed, snapshot_collection,
    transactions::{
        commit_with, driver_code, is_confirmed_body_retry, is_duplicate_key, is_transient,
        CommitFailure, CommitOperation, CommitResolution,
    },
    unsigned,
};
use mongodb::{
    error::{
        Error, ErrorKind, WriteFailure, TRANSIENT_TRANSACTION_ERROR,
        UNKNOWN_TRANSACTION_COMMIT_RESULT,
    },
    options::{
        Acknowledgment, ClientOptions, CollectionOptions, DatabaseOptions, ReadConcern,
        ReadConcernLevel, ReadPreference, SelectionCriteria, WriteConcern,
    },
    Client,
};
use serde::{Serialize, Serializer};
use std::cell::Cell;
use std::collections::VecDeque;
use std::time::Duration;

#[path = "boundary/bson_values.rs"]
mod bson_values;
#[path = "boundary/record_envelope.rs"]
mod record_envelope;
#[path = "boundary/snapshot_start.rs"]
mod snapshot_start;
#[path = "boundary/topology_query.rs"]
mod topology_query;
#[path = "boundary/transaction_classification.rs"]
mod transaction_classification;
#[path = "boundary/transaction_commit.rs"]
mod transaction_commit;

#[test]
fn integer_bounds_and_errors() {
    for (value, expected) in [
        (0, Some(0)),
        (32_768, Some(32_768)),
        (9_223_372_036_854_775_807, Some(9_223_372_036_854_775_807)),
        (9_223_372_036_854_775_808, None),
        (18_446_744_073_709_551_615, None),
    ] {
        assert_eq!(signed_value(value), expected);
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
        assert_eq!(unsigned_value(value), expected);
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

#[tokio::test]
async fn collection_concerns_preserve_existing_options() {
    let options = ClientOptions::builder()
        .default_database("snapshot_client_fixture".to_owned())
        .selection_criteria(SelectionCriteria::ReadPreference(ReadPreference::Primary))
        .write_concern(WriteConcern::builder().w(Acknowledgment::Nodes(1)).build())
        .build();
    let client = Client::with_options(options).unwrap();
    let database = client.database("fixture");
    let write = WriteConcern::builder()
        .w(Acknowledgment::Nodes(2))
        .journal(true)
        .w_timeout(Duration::from_secs(17))
        .build();
    let explicit = SelectionCriteria::ReadPreference(ReadPreference::Secondary {
        options: Default::default(),
    });
    let inherited_selection =
        SelectionCriteria::ReadPreference(ReadPreference::SecondaryPreferred {
            options: Default::default(),
        });
    let source = database.collection_with_options::<bson::Document>(
        " Source ",
        CollectionOptions::builder()
            .read_concern(ReadConcern::local())
            .write_concern(write.clone())
            .selection_criteria(explicit.clone())
            .build(),
    );
    let database_with_defaults = client.database_with_options(
        "fixture",
        DatabaseOptions::builder()
            .read_concern(ReadConcern::local())
            .write_concern(write.clone())
            .selection_criteria(inherited_selection.clone())
            .build(),
    );
    let inherited = database_with_defaults.collection::<bson::Document>(" Inherited ");
    let authority = majority_collection(&database_with_defaults, " Authority ");
    for (source, name, original_read, original_write, selection) in [
        (
            source,
            " Source ",
            ReadConcernLevel::Local,
            write.clone(),
            &explicit,
        ),
        (
            inherited,
            " Inherited ",
            ReadConcernLevel::Local,
            write,
            &inherited_selection,
        ),
        (
            authority,
            " Authority ",
            ReadConcernLevel::Majority,
            WriteConcern::majority(),
            &inherited_selection,
        ),
    ] {
        for (snapshot, expected) in [(false, &original_read), (true, &ReadConcernLevel::Snapshot)] {
            let result = snapshot_collection(&source, snapshot);
            assert_eq!(result.namespace().db, "fixture");
            assert_eq!(result.name(), name);
            assert_eq!(result.read_concern().map(|c| &c.level), Some(expected));
            let client_default = result.client().default_database();
            assert_eq!(
                client_default.as_ref().map(mongodb::Database::name),
                Some("snapshot_client_fixture")
            );
            assert_eq!(result.write_concern(), Some(&original_write));
            assert_eq!(result.selection_criteria(), Some(selection));
        }
        assert_eq!(
            source.read_concern().map(|c| &c.level),
            Some(&original_read)
        );
        assert_eq!(source.write_concern(), Some(&original_write));
        assert_eq!(source.selection_criteria(), Some(selection));
    }

    let default_client = Client::with_options(ClientOptions::default()).unwrap();
    let default_source = default_client
        .database("fixture")
        .collection::<bson::Document>("Unconfigured");
    for (snapshot, expected) in [(false, None), (true, Some(ReadConcernLevel::Snapshot))] {
        let result = snapshot_collection(&default_source, snapshot);
        assert_eq!(result.namespace(), default_source.namespace());
        assert_eq!(result.read_concern().map(|c| &c.level), expected.as_ref());
        assert_eq!(result.write_concern(), None);
        assert_eq!(result.selection_criteria(), None);
    }
}

fn command_error(code: i32) -> Error {
    let command = bson::deserialize_from_document(doc! {
        "code": code, "codeName": "Synthetic", "errmsg": "fixture",
    })
    .unwrap();
    Error::from(ErrorKind::Command(command))
}

fn write_error(code: i32) -> Error {
    let write = bson::deserialize_from_document(doc! {
        "code": code, "codeName": "Synthetic", "errmsg": "fixture",
    })
    .unwrap();
    Error::from(ErrorKind::Write(WriteFailure::WriteError(write)))
}

fn concern_error(code: i32, labels: &[&str]) -> Error {
    let concern = bson::deserialize_from_document(doc! {
        "code": code, "codeName": "Synthetic", "errmsg": "fixture", "errorLabels": labels,
    })
    .unwrap();
    Error::from(ErrorKind::Write(WriteFailure::WriteConcernError(concern)))
}

#[test]
fn driver_codes_keep_error_kind() {
    for code in [-11_000, 0, 10_999, 11_000, 11_001, 112] {
        for error in [command_error(code), write_error(code)] {
            assert_eq!(driver_code(&error), Some(code));
            assert_eq!(is_duplicate_key(&error), code == 11_000);
            assert_eq!(is_confirmed_body_retry(&error), code == 11_000);
        }
        let concern = concern_error(code, &[]);
        assert_eq!(driver_code(&concern), Some(code));
        assert!(!is_duplicate_key(&concern));
        assert!(!is_confirmed_body_retry(&concern));
    }
    let other = Error::custom("fixture");
    assert_eq!(driver_code(&other), None);
    assert!(!is_duplicate_key(&other));
    assert!(!is_confirmed_body_retry(&other));
}

#[test]
fn only_code_11000_reports_a_taken_sequence() {
    for (codes, has_concern, duplicate) in [
        (&[][..], false, false),
        (&[11_000][..], false, true),
        (&[11_000, 11_000][..], false, true),
        (&[11_000, 121][..], false, false),
        (&[121, 11_000][..], false, false),
        (&[112, 11_000, 251][..], false, false),
        (&[112, 251][..], false, false),
        (&[-11_000, 11_001, 0][..], false, false),
        (&[11_000][..], true, false),
        (&[][..], true, false),
    ] {
        let mut bulk = mongodb::error::BulkWriteError::default();
        let mut indexed = Vec::new();
        for (index, &code) in codes.iter().enumerate() {
            let ErrorKind::Write(WriteFailure::WriteError(write)) = *write_error(code).kind else {
                unreachable!()
            };
            bulk.write_errors.insert(index, write);
            indexed.push(doc! {"index": index as i32, "code": code, "errmsg": "fixture"});
        }
        let mut insert = doc! {"writeErrors": indexed};
        if has_concern {
            let ErrorKind::Write(WriteFailure::WriteConcernError(concern)) =
                *concern_error(64, &[]).kind
            else {
                unreachable!()
            };
            bulk.write_concern_errors.push(concern);
            insert.insert(
                "writeConcernError",
                doc! {
                    "code": 64_i32, "codeName": "WriteConcernFailed", "errmsg": "fixture",
                },
            );
        }
        let insert = bson::deserialize_from_document(insert).unwrap();
        for error in [
            Error::from(ErrorKind::InsertMany(insert)),
            Error::from(ErrorKind::BulkWrite(bulk)),
        ] {
            assert_eq!(driver_code(&error), None);
            assert_eq!(is_duplicate_key(&error), duplicate);
            assert_eq!(is_confirmed_body_retry(&error), duplicate);
        }
    }

    let missing = bson::deserialize_from_document(doc! {}).unwrap();
    assert!(!is_duplicate_key(&ErrorKind::InsertMany(missing).into()));
}

#[test]
fn unknown_commit_label_wins() {
    let insert = bson::deserialize_from_document(doc! {
        "writeErrors": [{ "index": 0_i32, "code": 11_000_i32, "errmsg": "fixture" }],
    })
    .unwrap();
    let mut bulk = mongodb::error::BulkWriteError::default();
    let ErrorKind::Write(WriteFailure::WriteError(write)) = *write_error(11_000).kind else {
        unreachable!()
    };
    bulk.write_errors.insert(0, write);
    let insert_duplicate = Error::from(ErrorKind::InsertMany(insert));
    let bulk_duplicate = Error::from(ErrorKind::BulkWrite(bulk));

    // Labels, body retry without a duplicate, body retry with a duplicate, commit failure
    for (labels, plain_retry, duplicate_retry, failure) in [
        (&[][..], false, true, "failed"),
        (&["TransientTransactionError"][..], true, true, "transient"),
        (
            &["UnknownTransactionCommitResult"][..],
            false,
            false,
            "unknown",
        ),
        (
            &[
                "TransientTransactionError",
                "UnknownTransactionCommitResult",
            ][..],
            false,
            false,
            "unknown",
        ),
        (
            &[
                "UnknownTransactionCommitResult",
                "TransientTransactionError",
            ][..],
            false,
            false,
            "unknown",
        ),
        (
            &[
                "transientTransactionError",
                "UnknownTransactionCommitResult ",
            ][..],
            false,
            true,
            "failed",
        ),
        (&["SyntheticLabel"][..], false, true, "failed"),
        (
            &["SyntheticLabel", "TransientTransactionError"][..],
            true,
            true,
            "transient",
        ),
        (
            &[
                "UnknownTransactionCommitResult",
                "SyntheticLabel",
                "TransientTransactionError",
            ][..],
            false,
            false,
            "unknown",
        ),
        (
            &[
                "TransientTransactionError",
                "UnknownTransactionCommitResult ",
            ][..],
            true,
            true,
            "transient",
        ),
    ] {
        for (replacement, code, duplicate) in [
            (None, Some(11_000), false),
            (Some(command_error(11_000)), Some(11_000), true),
            (Some(write_error(11_000)), Some(11_000), true),
            (Some(insert_duplicate.clone()), None, true),
            (Some(bulk_duplicate.clone()), None, true),
            (Some(command_error(-11_000)), Some(-11_000), false),
            (Some(write_error(112)), Some(112), false),
            (Some(Error::custom("fixture")), None, false),
        ] {
            let mut error = concern_error(11_000, labels);
            if let Some(replacement) = replacement {
                *error.kind = *replacement.kind;
            }
            assert_eq!(is_duplicate_key(&error), duplicate);
            assert_eq!(is_transient(&error), plain_retry);
            assert_eq!(
                is_confirmed_body_retry(&error),
                if duplicate {
                    duplicate_retry
                } else {
                    plain_retry
                }
            );
            let rendered = error.to_string();
            let kind = format!("{:?}", error.kind);
            let (actual, returned) = match CommitFailure::from(error) {
                CommitFailure::Unknown(value) => ("unknown", value),
                CommitFailure::Transient(value) => ("transient", value),
                CommitFailure::Failed(value) => ("failed", value),
            };
            assert_eq!(actual, failure);
            assert_eq!(driver_code(&returned), code);
            assert_eq!(returned.to_string(), rendered);
            assert_eq!(format!("{:?}", returned.kind), kind);
            assert_eq!(
                returned.contains_label(TRANSIENT_TRANSACTION_ERROR),
                labels.contains(&"TransientTransactionError")
            );
            assert_eq!(
                returned.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT),
                labels.contains(&"UnknownTransactionCommitResult")
            );
            for &label in labels {
                assert!(returned.contains_label(label));
            }
        }
    }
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

#[test]
fn index_cursor_requires_complete_document_batch() {
    use cma_kit_mongo::index_inventory::entries;
    assert_eq!(entries(&doc! {}), Err("Query index cursor malformed"));
    assert_eq!(
        entries(&doc! {"cursor": false}),
        Err("Query index cursor malformed")
    );
    assert_eq!(
        entries(&doc! {"cursor": {"firstBatch": false}}),
        Err("Query index cursor id malformed")
    );
    for invalid in [Bson::Null, Bson::Double(0.0), Bson::String("0".into())] {
        assert_eq!(
            entries(&doc! {"cursor":{"id":invalid,"firstBatch":[]}}),
            Err("Query index cursor id malformed")
        );
    }
    for id in [Bson::Int32(0), Bson::Int64(0)] {
        assert_eq!(
            entries(&doc! {"cursor": {"id": id.clone(), "firstBatch": []}}),
            Ok(vec![])
        );
        assert_eq!(
            entries(&doc! {"cursor": {"id": id.clone()}}),
            Err("Query index batch malformed")
        );
        let rows = vec![
            doc! {"name":"first","key":{"a":1}},
            doc! {"name":"second","key":{"b":-1}},
        ];
        assert_eq!(
            entries(&doc! {"cursor":{"id":id,"firstBatch":rows.clone()}}),
            Ok(rows)
        );
    }
    for id in [
        Bson::Int32(-1),
        Bson::Int64(1),
        Bson::Int32(i32::MAX),
        Bson::Int64(i64::MIN),
    ] {
        assert_eq!(
            entries(&doc! {"cursor":{"id":id,"firstBatch":[false]}}),
            Err("Query index inventory exceeds bound")
        );
    }
    assert_eq!(
        entries(&doc! {"cursor":{"id":0_i64,"firstBatch":false}}),
        Err("Query index batch malformed")
    );
    assert_eq!(
        entries(&doc! {"cursor":{"id":0_i64,"firstBatch":[{"name":"valid"},false]}}),
        Err("Query index entry malformed")
    );

    assert_eq!(
        entries(&doc! {"cursor":{"id": "0", "firstBatch":[null]}}),
        Err("Query index cursor id malformed")
    );
    assert_eq!(
        entries(&doc! {"cursor":{"id":i64::MAX,"nextBatch":[]}}),
        Err("Query index inventory exceeds bound")
    );
    assert_eq!(
        entries(&doc! {"cursor":{"id":0_i64,"nextBatch":[{"row":7}]}}),
        Err("Query index batch malformed")
    );
    assert_eq!(
        entries(&doc! {"cursor":{"id":0_i64,"firstBatch":[{"row":1},null,{"row":2}]}}),
        Err("Query index entry malformed")
    );
    let first = doc! {"key": {"later": -1, "earlier": 1}, "name": "first"};
    let retained = entries(&doc! {
        "ignored": true,
        "cursor": {
            "id": 0_i32,
            "nextBatch": "ignored",
            "firstBatch": [first.clone(), doc! {}, first.clone()],
        },
    })
    .unwrap();
    assert_eq!(retained, vec![first.clone(), doc! {}, first]);
    assert_eq!(
        retained[0]
            .get_document("key")
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["later", "earlier"]
    );

    // The adapter's requested batchSize is a server input. This parser checks the cursor id.
    let rows: Vec<_> = (0_i32..65).map(|row| doc! {"row": row}).collect();
    assert_eq!(
        entries(&doc! {"cursor": {"id":0_i64, "firstBatch":rows.clone()}}),
        Ok(rows)
    );
}

#[test]
fn strict_indexes_preserve_key_order_and_options() {
    use cma_kit_mongo::index_inventory::strict_missing;
    let desired = doc! {"name":"mixed","key":{"owner":1,"status":-1},"partialFilterExpression":{"pending":true}};
    let unrelated = doc! {"name":"different","key":{"created":1}};
    assert_eq!(
        strict_missing(std::slice::from_ref(&unrelated), &desired),
        Ok(vec![desired.clone()])
    );
    let mut accepted = desired.clone();
    accepted.insert("v", 2);
    accepted.insert("ns", "fixture.records");
    assert_eq!(
        strict_missing(&[unrelated.clone(), accepted], &desired),
        Ok(vec![])
    );
    let mut reordered = desired.clone();
    reordered.insert("key", doc! {"status":-1,"owner":1});
    let mut renamed = desired.clone();
    renamed.insert("name", "other");
    let mut changed = desired.clone();
    changed.insert("partialFilterExpression", doc! {"pending":false});
    let mut unknown_option = desired.clone();
    unknown_option.insert("unique", true);
    for row in [reordered, renamed, changed, unknown_option] {
        assert_eq!(
            strict_missing(&[unrelated.clone(), row], &desired),
            Err("Query index key or option drift")
        );
    }
    assert_eq!(
        strict_missing(&[desired.clone(), desired.clone()], &desired),
        Err("Query index key or option drift")
    );
    let id = doc! {"name":"_id_","key":{"_id":1},"collation":{"locale":"en"}};
    assert_eq!(
        strict_missing(&[id.clone(), desired.clone()], &desired),
        Err("Query collection has an unreviewed default collation")
    );
    assert_eq!(
        strict_missing(&[desired.clone(), desired.clone(), id], &desired),
        Err("Query collection has an unreviewed default collation")
    );

    let drift = Err("Query index key or option drift");
    let mut name_only = desired.clone();
    name_only.remove("key");
    let mut keys_only = desired.clone();
    keys_only.remove("name");
    let mut wrong_value = desired.clone();
    wrong_value.insert("key", doc! {"owner": 1, "status": 1});
    let mut missing_option = desired.clone();
    missing_option.remove("partialFilterExpression");
    for row in [
        name_only.clone(),
        keys_only.clone(),
        wrong_value,
        missing_option,
    ] {
        assert_eq!(strict_missing(&[row], &desired), drift);
    }
    // Missing keys never match, even when both names agree.
    assert_eq!(
        strict_missing(std::slice::from_ref(&name_only), &name_only),
        drift
    );
    // A matching row cannot hide a later conflict on either dimension.
    for conflict in [name_only, keys_only] {
        assert_eq!(
            strict_missing(&[desired.clone(), conflict], &desired),
            drift
        );
    }
}

#[test]
fn strict_index_keys_compare_positions_and_bson_values() {
    use cma_kit_mongo::index_inventory::strict_missing;

    let desired = doc! {"name":"compound","key":{"a":1_i32,"b":-1_i32,"c":"hashed"}};
    let drift = Err("Query index key or option drift");
    for keys in [
        doc! {"a":1_i32,"b":-1_i32},
        doc! {"a":1_i32,"b":-1_i32,"c":"hashed","d":1_i32},
        doc! {"a":1_i32,"c":"hashed","b":-1_i32},
        doc! {"a":1_i32,"b":-1_i32,"C":"hashed"},
        doc! {"a":1_i64,"b":-1_i32,"c":"hashed"},
        doc! {"a":1_i32,"b":-1_i32,"c":"HASHED"},
    ] {
        assert_eq!(
            strict_missing(&[doc! {"name":"compound","key":keys.clone()}], &desired),
            drift
        );
        assert_eq!(
            strict_missing(&[doc! {"name":"other","key":keys}], &desired),
            Ok(vec![desired.clone()])
        );
    }
    assert_eq!(
        strict_missing(
            &[doc! {"name":"other","key":{"a":1_i32,"b":-1_i32,"c":"hashed"}}],
            &desired
        ),
        drift
    );
    let empty = doc! {"name":"empty","key":{}};
    assert_eq!(
        strict_missing(std::slice::from_ref(&empty), &empty),
        Ok(vec![])
    );
    for malformed in [
        doc! {"name":"empty"},
        doc! {"name":"empty","key":null},
        doc! {"name":"empty","key":[]},
        doc! {"name":"empty","key":"{}"},
    ] {
        assert_eq!(
            strict_missing(std::slice::from_ref(&malformed), &empty),
            drift
        );
        assert_eq!(
            strict_missing(std::slice::from_ref(&malformed), &malformed),
            drift
        );
    }
}

#[test]
fn strict_index_matches_raw_names_and_checks_global_collation() {
    use cma_kit_mongo::index_inventory::strict_missing;

    let nameless = doc! {"key":{"a":1}};
    let null_name = doc! {"name":null,"key":{"a":1}};
    let numeric_name = doc! {"name":5_i32,"key":{"a":1}};
    let drift = Err("Query index key or option drift");
    for desired in [&nameless, &null_name, &numeric_name] {
        assert_eq!(
            strict_missing(std::slice::from_ref(desired), desired),
            Ok(vec![])
        );
    }
    assert_eq!(strict_missing(&[null_name], &nameless), drift);
    assert_eq!(
        strict_missing(&[doc! {"name":5_i64,"key":{"a":1}}], &numeric_name),
        drift
    );
    assert_eq!(strict_missing(&[doc! {}], &nameless), drift);

    let desired = doc! {"name":"candidate","key":{"a":1}};
    let unrelated = [
        doc! {"name":"_ID_","key":{"_id":1},"collation":null},
        doc! {"name":"_id_ ","key":{"_id":1},"collation":false},
        doc! {"name":"_id_","key":{"_id":1}},
        doc! {"name":"_id_","key":{"_id":1},"Collation":null},
    ];
    assert_eq!(
        strict_missing(&unrelated, &desired),
        Ok(vec![desired.clone()])
    );
    assert_eq!(
        strict_missing(&[desired.clone(), desired.clone()], &desired),
        drift
    );
    for collation in [Bson::Null, Bson::Boolean(false), doc! {}.into()] {
        let id = doc! {"name":"_id_","key":null,"collation":collation};
        assert_eq!(
            strict_missing(&[desired.clone(), desired.clone(), id], &desired),
            Err("Query collection has an unreviewed default collation")
        );
    }
}

#[test]
fn strict_index_requires_listed_options_and_only_ignores_v_and_ns_extras() {
    use cma_kit_mongo::index_inventory::strict_missing;

    let drift = Err("Query index key or option drift");
    let desired = doc! {"name":"indexed","key":{"a":1},"expireAfterSeconds":0_i64,"hidden":false};
    let reordered = doc! {
        "v": null, "ns": null, "hidden": false, "expireAfterSeconds": 0_i64,
        "key": {"a":1}, "name": "indexed",
    };
    assert_eq!(
        strict_missing(std::slice::from_ref(&reordered), &desired),
        Ok(vec![])
    );
    for (field, value) in [
        ("V", Bson::Int32(2)),
        ("NS", Bson::Null),
        ("expireAfterSeconds", Bson::Int32(0)),
        ("hidden", Bson::Boolean(true)),
        ("extra", Bson::Null),
    ] {
        let mut row = reordered.clone();
        row.insert(field, value);
        assert_eq!(strict_missing(&[row], &desired), drift);
    }
    for field in ["v", "ns", "hidden"] {
        let mut row = reordered.clone();
        row.remove(field);
        assert_eq!(strict_missing(&[row], &reordered), drift);
    }

    let without_hidden = doc! {"name":"indexed","key":{"a":1},"expireAfterSeconds":0_i64};
    assert_eq!(
        strict_missing(std::slice::from_ref(&reordered), &without_hidden),
        drift
    );
    for (field, value) in [
        ("v", Bson::Int32(2)),
        ("ns", Bson::String("fixture.records".into())),
    ] {
        let mut row = reordered.clone();
        row.insert(field, value);
        assert_eq!(strict_missing(&[row], &reordered), drift);
    }
}

#[test]
fn topology_rules_and_errors_preserve_precedence() {
    use cma_kit_mongo::topology::{
        check::{check_transaction_server, TopologyRefusal},
        require_transaction_topology, validate_transaction_server, TopologyError,
    };
    use std::fmt::Debug;
    use std::future::Future;

    const STANDALONE: &str = "transactions require a replica set or mongos";
    const MISSING_WIRE: &str = "MongoDB did not report a usable maxWireVersion";

    fn assert_refusal_traits<T: Copy + Clone + Eq + PartialEq + Debug>() {}
    fn clone_value<T: Clone>(value: &T) -> T {
        value.clone()
    }
    assert_refusal_traits::<TopologyRefusal>();

    let refusals = [
        TopologyRefusal::Standalone,
        TopologyRefusal::MissingMaxWireVersion,
        TopologyRefusal::UnsupportedMaxWireVersion(12),
        TopologyRefusal::UnsupportedMaxWireVersion(11),
    ];
    for (i, left) in refusals.iter().enumerate() {
        assert_eq!(clone_value(left), *left);
        for (j, right) in refusals.iter().enumerate() {
            assert_eq!(left == right, i == j);
        }
    }
    assert_eq!(format!("{:?}", TopologyRefusal::Standalone), "Standalone");
    assert_eq!(
        format!("{:?}", TopologyRefusal::MissingMaxWireVersion),
        "MissingMaxWireVersion"
    );
    assert_eq!(
        format!("{:?}", TopologyRefusal::UnsupportedMaxWireVersion(-7)),
        "UnsupportedMaxWireVersion(-7)"
    );

    for (has_set_name, msg) in [
        (true, None),
        (true, Some("")),
        (true, Some("ISDBGRID")),
        (true, Some("isdbgrid")),
        (false, Some("isdbgrid")),
    ] {
        for version in [13_i64, 14, 25, i64::MAX] {
            assert_eq!(
                check_transaction_server(has_set_name, msg, Some(version)),
                Ok(())
            );
        }
        assert_eq!(
            check_transaction_server(has_set_name, msg, None),
            Err(TopologyRefusal::MissingMaxWireVersion)
        );
        for version in [i64::MIN, -1, 0, 12] {
            assert_eq!(
                check_transaction_server(has_set_name, msg, Some(version)),
                Err(TopologyRefusal::UnsupportedMaxWireVersion(version))
            );
        }
    }

    for msg in [
        None,
        Some(""),
        Some("ISDBGRID"),
        Some(" isdbgrid "),
        Some("isdbgrid "),
        Some(" isdbgrid"),
        Some("isdbgrid\0"),
        Some("isdbgr\u{0456}d"),
        Some("isdbgrid2"),
        Some("mongos"),
    ] {
        for version in [
            None,
            Some(i64::MIN),
            Some(-1),
            Some(0),
            Some(12),
            Some(13),
            Some(i64::MAX),
        ] {
            assert_eq!(
                check_transaction_server(false, msg, version),
                Err(TopologyRefusal::Standalone)
            );
        }
    }

    for reply in [
        doc! { "setName": "rs0", "maxWireVersion": 13_i32 },
        doc! { "setName": "rs0", "maxWireVersion": 13_i64 },
        doc! { "setName": "", "maxWireVersion": 13_i32 },
        doc! { "setName": " \u{03b2} ", "msg": ["isdbgrid"], "maxWireVersion": 13_i64 },
        doc! { "setName": "rs0", "msg": "other", "maxWireVersion": i32::MAX },
        doc! { "setName": "rs0", "msg": false, "maxWireVersion": i64::MAX },
        doc! { "setName": "rs0", "msg": "isdbgrid", "maxWireVersion": 21_i32 },
        doc! { "msg": "isdbgrid", "maxWireVersion": 13_i32 },
        doc! { "msg": "isdbgrid", "maxWireVersion": 25_i64 },
        doc! { "msg": "isdbgrid", "maxWireVersion": i32::MAX },
        doc! { "msg": "isdbgrid", "maxWireVersion": i64::MAX },
        doc! { "setName": Bson::Null, "msg": "isdbgrid", "maxWireVersion": 13_i64 },
        doc! { "setName": 1_i32, "msg": "isdbgrid", "maxWireVersion": 13_i32 },
    ] {
        assert_eq!(validate_transaction_server(&reply), Ok(()));
    }

    for reply in [
        doc! {},
        doc! { "maxWireVersion": 25_i32 },
        doc! { "maxWireVersion": 12_i32 },
        doc! { "maxWireVersion": "bad" },
        doc! { "setName": Bson::Null, "maxWireVersion": 25_i32 },
        doc! { "setName": 1_i32 },
        doc! { "setName": 1_i32, "maxWireVersion": 25_i32 },
        doc! { "setName": true, "maxWireVersion": 25_i32 },
        doc! { "setName": doc! {}, "maxWireVersion": 25_i32 },
        doc! { "set_name": "rs0", "maxWireVersion": 25_i32 },
        doc! { "setname": "rs0", "maxWireVersion": 25_i32 },
        doc! { "msg": "ISDBGRID", "maxWireVersion": 12_i32 },
        doc! { "msg": "ISDBGRID", "maxWireVersion": 25_i32 },
        doc! { "msg": " isdbgrid ", "maxWireVersion": 25_i32 },
        doc! { "msg": "isdbgrid ", "maxWireVersion": 25_i32 },
        doc! { "msg": " isdbgrid", "maxWireVersion": 25_i32 },
        doc! { "msg": "isdbgrid\0", "maxWireVersion": 13_i64 },
        doc! { "msg": "isdbgr\u{0456}d", "maxWireVersion": 13_i64 },
        doc! { "msg": ["isdbgrid"], "maxWireVersion": 13_i64 },
        doc! { "msg": 1_i32, "maxWireVersion": 25_i32 },
        doc! { "msg": Bson::Null, "maxWireVersion": 25_i32 },
    ] {
        assert_eq!(
            validate_transaction_server(&reply),
            Err(STANDALONE.to_string())
        );
    }

    for base in [
        doc! { "setName": "rs0" },
        doc! { "setName": "" },
        doc! { "msg": "isdbgrid" },
        doc! { "setName": "", "msg": "isdbgrid", "max_wire_version": 27_i32 },
    ] {
        assert_eq!(
            validate_transaction_server(&base),
            Err(MISSING_WIRE.to_string())
        );
        let mut wrong_key = base.clone();
        wrong_key.insert("max_wire_version", 13_i32);
        assert_eq!(
            validate_transaction_server(&wrong_key),
            Err(MISSING_WIRE.to_string())
        );
        for invalid in [
            Bson::Null,
            Bson::Boolean(true),
            Bson::Double(13.0),
            Bson::String("13".into()),
            Bson::Document(doc! {}),
            Bson::Array(vec![Bson::Int32(13)]),
        ] {
            let mut reply = base.clone();
            reply.insert("maxWireVersion", invalid);
            assert_eq!(
                validate_transaction_server(&reply),
                Err(MISSING_WIRE.to_string())
            );
        }
        for (wire, expected_reported) in [
            (Bson::Int32(12), "12".to_string()),
            (Bson::Int64(12), "12".to_string()),
            (Bson::Int32(0), "0".to_string()),
            (Bson::Int32(-1), "-1".to_string()),
            (Bson::Int32(i32::MIN), i32::MIN.to_string()),
            (Bson::Int64(i64::MIN), i64::MIN.to_string()),
        ] {
            let mut reply = base.clone();
            reply.insert("maxWireVersion", wire);
            assert_eq!(
                validate_transaction_server(&reply),
                Err(format!(
                    "snapshot reads require MongoDB 5.0 or later (maxWireVersion >= 13); server reported {expected_reported}"
                ))
            );
        }
    }

    let query_error = Error::custom("fixture query refusal");
    let expected_query = query_error.to_string();
    match TopologyError::Query(query_error) {
        TopologyError::Query(error) => assert_eq!(error.to_string(), expected_query),
        TopologyError::Unsupported(_) => panic!("expected query error variant"),
    }
    match TopologyError::Unsupported("fixture unsupported detail".into()) {
        TopologyError::Unsupported(detail) => assert_eq!(detail, "fixture unsupported detail"),
        TopologyError::Query(_) => panic!("expected unsupported error variant"),
    }

    let _ = |database: &mongodb::Database| {
        fn assert_future<F: Future<Output = Result<(), TopologyError>> + Send>(_: F) {}
        assert_future(require_transaction_topology(database));
    };
}

#[test]
fn retry_delays_preserve_bounds() {
    use cma_kit_mongo::retry::{contention_delay, transient_retry_delay};
    use std::time::Duration;

    for (attempt, base) in [(1, 10), (2, 20), (3, 40), (4, 80), (usize::MAX, 80)] {
        assert_eq!(contention_delay(attempt, 0), Duration::from_millis(base));
        assert_eq!(
            contention_delay(attempt, u64::MAX),
            Duration::from_millis(base + 15)
        );
        let expected: Vec<_> = (base..=base + 7).map(Duration::from_millis).collect();
        let mut observed: Vec<_> = (0..8).map(|_| transient_retry_delay(attempt)).collect();
        observed.sort_unstable();
        assert_eq!(observed, expected);
    }
    assert_eq!(contention_delay(0, u64::MAX), Duration::ZERO);

    let before = transient_retry_delay(1).as_millis();
    assert_eq!(transient_retry_delay(0), Duration::ZERO);
    assert_eq!(transient_retry_delay(1).as_millis(), 10 + (before - 9) % 8);

    assert_eq!(contention_delay(1, 1 << 63), Duration::from_millis(11));
    assert_eq!(contention_delay(64, 1), Duration::from_millis(81));
}

#[test]
fn abort_and_conflict_classification() {
    use cma_kit_mongo::transactions::{
        acknowledged_abort_reply, is_confirmed_abort_error, is_transaction_write_conflict,
    };
    use mongodb::bson::doc;

    for ok in [Bson::Int32(1), Bson::Int64(1), Bson::Double(1.0)] {
        assert!(acknowledged_abort_reply(&doc! {"ok": ok.clone()}));
        assert!(!acknowledged_abort_reply(
            &doc! {"ok": ok.clone(), "errorLabels": []}
        ));
        assert!(!acknowledged_abort_reply(
            &doc! {"ok": ok, "writeConcernError": null}
        ));
    }
    for refusal in [
        Bson::String("1".into()),
        Bson::Boolean(true),
        Bson::Double(0.999),
        Bson::Double(2.0),
        Bson::Double(f64::NAN),
        Bson::Double(f64::INFINITY),
        Bson::Decimal128("1".parse().unwrap()),
    ] {
        assert!(!acknowledged_abort_reply(&doc! {"ok": refusal}));
    }

    for (code, labels, expected_conflict, expected_abort) in [
        (112, &[][..], false, false),
        (112, &["TransientTransactionError"][..], true, false),
        (
            112,
            &[
                "TransientTransactionError",
                "UnknownTransactionCommitResult",
            ][..],
            false,
            false,
        ),
        (113, &["TransientTransactionError"][..], false, false),
        (251, &[][..], false, true),
        (251, &["UnknownTransactionCommitResult"][..], false, false),
    ] {
        let mut command = concern_error(code, labels);
        *command.kind = *command_error(code).kind;
        let mut write = command.clone();
        *write.kind = *write_error(code).kind;
        assert_eq!(is_transaction_write_conflict(&command), expected_conflict);
        assert_eq!(is_transaction_write_conflict(&write), expected_conflict);
        assert!(!is_transaction_write_conflict(&concern_error(code, labels)));
        assert_eq!(is_confirmed_abort_error(&command), expected_abort);
        assert!(!is_confirmed_abort_error(&write));
    }
}

#[tokio::test]
async fn snapshot_session_binds_one_application_database() {
    use cma_kit_mongo::session::{bind, open};
    use mongodb::options::ClientOptions;

    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let address = listener.local_addr().unwrap();

    for name in ["admin", "local", "config"] {
        let uri = format!("mongodb://{address}/{name}?serverSelectionTimeoutMS=100");
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        let client = mongodb::Client::with_options(options.clone()).unwrap();
        let mut session = client.start_session().await.unwrap();
        assert!(open(&mut session).await.is_ok());

        bind(&mut options, "fixture");
        assert_eq!(options.default_database.as_deref(), Some("fixture"));
        let client = mongodb::Client::with_options(options).unwrap();
        let mut session = client.start_session().await.unwrap();
        let error = open(&mut session).await.unwrap_err();
        assert!(cma_kit_mongo::transactions::server_selection_failed(&error));
    }
    let timeout = std::io::Error::new(std::io::ErrorKind::TimedOut, "synthetic timeout");
    for error in [command_error(6), write_error(6), Error::from(timeout)] {
        assert!(!cma_kit_mongo::transactions::server_selection_failed(
            &error
        ));
    }
}

#[tokio::test(start_paused = true)]
async fn contention_backoff_skips_first_attempt() {
    use cma_kit_mongo::retry::contention_backoff;
    use tokio::time::Instant;

    let before = Instant::now();
    contention_backoff(0).await;
    assert_eq!(before.elapsed(), Duration::ZERO);

    for (attempt, minimum, maximum) in [(1, 10, 25), (2, 20, 35), (4, 80, 95), (65, 80, 95)] {
        let before = Instant::now();
        contention_backoff(attempt).await;
        assert!(
            (Duration::from_millis(minimum)..=Duration::from_millis(maximum))
                .contains(&before.elapsed())
        );
    }
}

#[path = "boundary/guarded_write_rules.rs"]
mod guarded_write_rules;

#[path = "boundary/unknown_commit_readback.rs"]
mod unknown_commit_readback;

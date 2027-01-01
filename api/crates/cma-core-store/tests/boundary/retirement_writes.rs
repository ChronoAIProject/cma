use cma_core_store::agent_log_segments::{writer_commit::queued, TransactionLogError};
use cma_core_store::operation_claims::folded_retirement::OperationClaimCollision;
use cma_core_store::sandbox_transactions::{
    retirement_attempts::OutboxIdentityCollision,
    retirement_writes::{
        bulk_failure, bulk_write_error, failed_indexes, first_refused_write, outbox_write_error,
        raw_doc_to_exact_document, reported_error,
        rules::{
            bulk_write_unsupported, first_refused, index_name_range, outbox_identity_duplicate,
            retirement_write_failure, retirement_write_result, text_place, BulkFailure,
            FailedIndex, RefusedWrite, RetirementWriteResult, WriteFailureStep,
        },
        single_write_error, verify_bulk_results, write_applied, write_one, PlannedWrite,
        RetirementWriteBatch, WriteCheck, WriteErrorClass,
    },
    ApplyError,
};
use layer2_core::sandbox::{agent_io::CommandLedgerError, store::SandboxStoreError};
use mongodb::{
    bson::{self, doc, Bson, Document, RawDocumentBuf},
    error::{BulkWriteError, Error, ErrorKind, InsertManyError, WriteConcernError, WriteFailure},
    options::{DeleteOneModel, UpdateModifications, WriteModel},
    results::{UpdateResult, VerboseBulkWriteResult},
    Client, Namespace,
};

const CHECKS: [WriteCheck; 4] = [
    WriteCheck::None,
    WriteCheck::MatchedOne,
    WriteCheck::MatchedOneCommand,
    WriteCheck::MatchedOneOrUpserted,
];
const CLASSES: [WriteErrorClass; 5] = [
    WriteErrorClass::Default,
    WriteErrorClass::OutboxDebt,
    WriteErrorClass::SandboxEvent,
    WriteErrorClass::SegmentedLog,
    WriteErrorClass::OperationClaim,
];

fn namespace(collection: &str) -> Namespace {
    Namespace::new("retirement_writes_fixture", collection)
}

fn message(place: &str) -> String {
    format!("E11000 duplicate key error collection: fixture.{place} dup key: {{ _id: \"a.b\" }}")
}

fn reply(code: i32, message: &str) -> Document {
    doc! { "index": 0_i64, "code": code, "codeName": "Fixture", "errmsg": message }
}

fn concern() -> WriteConcernError {
    bson::deserialize_from_document(reply(64, "fixture")).unwrap()
}

fn write(code: i32, message: &str) -> Error {
    let write = bson::deserialize_from_document(reply(code, message)).unwrap();
    ErrorKind::Write(WriteFailure::WriteError(write)).into()
}

fn command(code: i32, message: &str) -> Error {
    let command = bson::deserialize_from_document(reply(code, message)).unwrap();
    ErrorKind::Command(command).into()
}

fn insert_many(writes: &[(i32, &str)], refused_concern: bool) -> Error {
    let writes = writes.iter().map(|(code, message)| reply(*code, message));
    let row = doc! { "writeErrors": writes.collect::<Vec<_>>() };
    let mut batch: InsertManyError = bson::deserialize_from_document(row).unwrap();
    batch.write_concern_error = refused_concern.then(concern);
    ErrorKind::InsertMany(batch).into()
}

fn bulk(writes: &[(usize, i32, &str)], refused_concern: bool) -> Error {
    let mut batch = BulkWriteError::default();
    for (index, code, message) in writes {
        let write = bson::deserialize_from_document(reply(*code, message)).unwrap();
        batch.write_errors.insert(*index, write);
    }
    batch
        .write_concern_errors
        .extend(refused_concern.then(concern));
    ErrorKind::BulkWrite(batch).into()
}

fn planned(check: WriteCheck, error_class: WriteErrorClass) -> PlannedWrite {
    let mut batch = RetirementWriteBatch::default();
    batch.push_update_one(
        namespace("rows"),
        doc! {},
        doc! {},
        false,
        check,
        error_class,
    );
    let write = &batch.planned()[0];
    PlannedWrite {
        model: write.model.clone(),
        check: write.check,
        error_class: write.error_class,
    }
}

/// The error that the caller finally sees, without its driver text.
fn seen(error: ApplyError) -> &'static str {
    match error {
        ApplyError::Domain(SandboxStoreError::Conflict) => "conflict",
        ApplyError::Domain(SandboxStoreError::SequenceConflict) => "sequence",
        ApplyError::Domain(_) => "other domain",
        ApplyError::Driver(error) if error.get_custom::<OutboxIdentityCollision>().is_some() => {
            "outbox identity"
        }
        ApplyError::Driver(error) if error.get_custom::<OperationClaimCollision>().is_some() => {
            "claim"
        }
        ApplyError::Driver(_) => "driver",
    }
}

#[test]
fn each_failed_check_keeps_its_error() {
    use RetirementWriteResult::{Applied, CommandConflict, Conflict, ProofMissing};
    let refusals = [Applied, Conflict, CommandConflict, ProofMissing];
    for (check, refusal) in CHECKS.into_iter().zip(refusals) {
        for matched in [0, 1, 2, u64::MAX] {
            for upserted in [false, true] {
                let inserted = check == WriteCheck::MatchedOneOrUpserted && upserted;
                let expected = if matched == 1 || inserted {
                    Applied
                } else {
                    refusal
                };
                assert_eq!(retirement_write_result(check, matched, upserted), expected);
            }
        }
    }
    assert!(write_applied(Applied).is_ok());
    assert!(matches!(
        write_applied(Conflict),
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));
    for (result, text) in [
        (CommandConflict, CommandLedgerError::Conflict.to_string()),
        (
            ProofMissing,
            "Agent log active proof write did not apply".into(),
        ),
    ] {
        let Err(ApplyError::Domain(SandboxStoreError::Corrupt(found))) = write_applied(result)
        else {
            panic!("expected a corrupt store");
        };
        assert_eq!(found, text);
    }
}

#[test]
fn an_answered_batch_is_checked_write_by_write() {
    let writes = CHECKS.map(|check| planned(check, WriteErrorClass::Default));
    let mut result = VerboseBulkWriteResult::default();
    // A write without a result matched nothing. The first failed check is reported.
    assert!(verify_bulk_results(&writes[..1], &result).is_ok());
    assert_eq!(
        seen(verify_bulk_results(&writes, &result).unwrap_err()),
        "conflict"
    );
    for index in [1, 2] {
        let mut update = UpdateResult::default();
        update.matched_count = 1;
        result.update_results.insert(index, update);
    }
    assert!(verify_bulk_results(&writes[..3], &result).is_ok());
    assert_eq!(
        seen(verify_bulk_results(&writes, &result).unwrap_err()),
        "other domain"
    );
    let mut inserted = UpdateResult::default();
    inserted.upserted_id = Some(Bson::Int64(1));
    result.update_results.insert(3, inserted);
    assert!(verify_bulk_results(&writes, &result).is_ok());
}

#[test]
fn only_an_old_server_gets_the_writes_one_by_one() {
    for (failure, single) in [
        (BulkFailure::IncompatibleServer, true),
        (BulkFailure::Command(59), true),
        (BulkFailure::Command(58), false),
        (BulkFailure::Command(60), false),
        (BulkFailure::Command(-59), false),
        (BulkFailure::Other, false),
    ] {
        assert_eq!(bulk_write_unsupported(failure), single);
    }
    let command = bson::deserialize_from_document(reply(59, "no such command")).unwrap();
    let concern = bson::deserialize_from_document(reply(59, "concern")).unwrap();
    for (kind, failure) in [
        (ErrorKind::Command(command), BulkFailure::Command(59)),
        (
            ErrorKind::Write(WriteFailure::WriteConcernError(concern)),
            BulkFailure::Other,
        ),
    ] {
        assert_eq!(bulk_failure(&kind.into()), failure);
    }
    assert_eq!(bulk_failure(&write(59, "write")), BulkFailure::Other);
    assert_eq!(
        bulk_failure(&bulk(&[(0, 59, "write")], false)),
        BulkFailure::Other
    );
    assert_eq!(bulk_failure(&Error::custom("fixture")), BulkFailure::Other);
}

#[test]
fn the_first_refused_write_of_a_batch_decides_its_error() {
    use WriteFailureStep::{Conflict, Driver, OperationClaim, OutboxDebt, SequenceConflict};
    let meanings = [
        Driver,
        OutboxDebt,
        SequenceConflict,
        Conflict,
        OperationClaim,
    ];
    for (class, meaning) in CLASSES.into_iter().zip(meanings) {
        for bits in 0..8 {
            let [unknown, concern, duplicate] = [1, 2, 4].map(|bit| bits & bit != 0);
            for first_code in [duplicate.then_some(11_000), Some(11_001)] {
                let refused = RefusedWrite::InBatch {
                    concern,
                    first_code,
                };
                let named = !unknown && !concern && first_code == Some(11_000);
                let expected = if named { meaning } else { Driver };
                assert_eq!(
                    retirement_write_failure(unknown, refused, Some(class)),
                    expected
                );
            }
            let refused = RefusedWrite::Single {
                duplicate_key: duplicate,
            };
            let expected = if duplicate && !unknown {
                meaning
            } else {
                Driver
            };
            assert_eq!(
                retirement_write_failure(unknown, refused, Some(class)),
                expected
            );
            assert_eq!(retirement_write_failure(unknown, refused, None), Driver);
        }
    }

    let place = message("sandbox_events index: _id_");
    let writes = CLASSES.map(|class| planned(WriteCheck::None, class));
    let two = bulk(&[(3, 11_000, &place), (2, 11_000, &place)], false);
    assert_eq!(first_refused_write(&two), (false, Some((2, 11_000))));
    assert_eq!(seen(bulk_write_error(&writes, two)), "sequence");
    for order in [[(2, 112), (3, 11_000)], [(3, 11_000), (2, 112)]] {
        assert_eq!(first_refused(&order), Some((2, 112)));
        let later = bulk(
            &order.map(|(index, code)| (index, code, place.as_str())),
            false,
        );
        assert_eq!(first_refused_write(&later), (false, Some((2, 112))));
        assert_eq!(seen(bulk_write_error(&writes, later)), "driver");
    }
    for order in [[(2, 11_000), (3, 112)], [(3, 112), (2, 11_000)]] {
        assert_eq!(first_refused(&order), Some((2, 11_000)));
        let first = bulk(
            &order.map(|(index, code)| (index, code, place.as_str())),
            false,
        );
        assert_eq!(seen(bulk_write_error(&writes, first)), "sequence");
    }
    assert_eq!(first_refused(&[]), None);
    let unsure = bulk(&[(3, 11_000, &place)], true);
    assert_eq!(first_refused_write(&unsure), (true, Some((3, 11_000))));
    assert_eq!(seen(bulk_write_error(&writes, unsure)), "driver");
    let outside = bulk(&[(5, 11_000, &place)], false);
    assert_eq!(seen(bulk_write_error(&writes, outside)), "driver");
    assert_eq!(first_refused_write(&bulk(&[], false)), (false, None));
    assert_eq!(first_refused_write(&write(11_000, &place)), (false, None));
    assert_eq!(
        seen(bulk_write_error(&writes, write(11_000, &place))),
        "driver"
    );
}

#[test]
fn a_single_duplicate_gets_the_meaning_of_its_record() {
    let outbox = message("outbox_debts index: debt_key_1");
    let meanings = ["driver", "outbox identity", "sequence", "conflict", "claim"];
    for (class, meaning) in CLASSES.into_iter().zip(meanings) {
        assert_eq!(
            seen(single_write_error(class, write(11_000, &outbox))),
            meaning
        );
        assert_eq!(
            seen(single_write_error(class, command(11_000, &outbox))),
            meaning
        );
        assert_eq!(
            seen(single_write_error(class, write(112, &outbox))),
            "driver"
        );
        assert_eq!(
            seen(single_write_error(class, Error::custom("fixture"))),
            "driver"
        );
    }
}

#[test]
fn each_failure_step_keeps_its_error() {
    use WriteFailureStep::{Conflict, Driver, OperationClaim, OutboxDebt, SequenceConflict};
    let outbox = message("outbox_debts index: _id_");
    for (step, expected) in [
        (Driver, "driver"),
        (OutboxDebt, "outbox identity"),
        (SequenceConflict, "sequence"),
        (Conflict, "conflict"),
        (OperationClaim, "claim"),
    ] {
        let error = write(11_000, &outbox);
        let text = error.to_string();
        let reported = reported_error(step, error);
        if let ApplyError::Driver(error) = &reported {
            let outbox = error.get_custom::<OutboxIdentityCollision>();
            let claim = error.get_custom::<OperationClaimCollision>();
            let original = outbox
                .map(|marker| &marker.0)
                .or(claim.map(|marker| &marker.0));
            assert_eq!(original.unwrap_or(error).to_string(), text);
        }
        assert_eq!(seen(reported), expected);
    }
    let other = write(11_000, &message("outbox_debts index: other"));
    assert_eq!(seen(reported_error(OutboxDebt, other)), "driver");
}

#[test]
fn only_the_two_outbox_identity_indexes_are_marked() {
    let named = |code, index| FailedIndex { code, index };
    let own = named(11_000, Some("outbox_debts index: _id_"));
    let key = named(11_000, Some("outbox_debts index: debt_key_1"));
    for (unknown, concern, writes, marked) in [
        (false, false, vec![own], true),
        (false, false, vec![own, key, own], true),
        (true, false, vec![own], false),
        (false, true, vec![own], false),
        (false, false, vec![], false),
        (false, false, vec![own, named(11_000, None)], false),
        (false, false, vec![named(112, own.index), own], false),
        (
            false,
            false,
            vec![key, named(11_000, Some("sandbox_events index: _id_"))],
            false,
        ),
    ] {
        assert_eq!(outbox_identity_duplicate(unknown, concern, &writes), marked);
    }

    let (id, key_text) = (
        message("outbox_debts index: _id_"),
        message("outbox_debts index: debt_key_1"),
    );
    for error in [
        write(11_000, &id),
        command(11_000, &id),
        insert_many(&[(11_000, &id)], false),
        bulk(&[(4, 11_000, &id)], false),
    ] {
        assert_eq!(failed_indexes(&error), (false, vec![own]));
        assert_eq!(seen(outbox_write_error(error)), "outbox identity");
    }
    let both = insert_many(&[(11_000, &id), (11_000, &key_text)], false);
    assert_eq!(failed_indexes(&both), (false, vec![own, key]));
    assert_eq!(seen(outbox_write_error(both)), "outbox identity");
    for refused in [
        insert_many(&[(11_000, &id)], true),
        bulk(&[(4, 11_000, &id)], true),
    ] {
        assert_eq!(failed_indexes(&refused), (true, vec![own]));
        assert_eq!(seen(outbox_write_error(refused)), "driver");
    }
    for text in [
        "fixture.outbox_debts index: _id_ dup key: { _id: 1 }",
        "E11000 collection: fixture.outbox_debts index: _id_",
        "E11000 collection: outbox_debts dup key: { _id: 1 }",
    ] {
        assert_eq!(
            failed_indexes(&write(11_000, text)),
            (false, vec![named(11_000, None)])
        );
    }
    let concern = Error::from(ErrorKind::Write(WriteFailure::WriteConcernError(concern())));
    for error in [concern, Error::custom("fixture")] {
        assert_eq!(failed_indexes(&error), (false, vec![]));
        assert_eq!(seen(outbox_write_error(error)), "driver");
    }
}

#[test]
fn a_planned_write_keeps_its_model_its_check_and_its_class() {
    let mut batch = RetirementWriteBatch::default();
    let (row, filter) = (doc! { "_id": "row", "n": 1 }, doc! { "_id": "row" });
    let update = doc! { "$set": { "n": 2 } };
    let (check, class) = (
        WriteCheck::MatchedOneOrUpserted,
        WriteErrorClass::SegmentedLog,
    );
    batch.push_insert(
        namespace("events"),
        row.clone(),
        WriteErrorClass::SandboxEvent,
    );
    for upsert in [false, true] {
        let (filter, update, row) = (filter.clone(), update.clone(), row.clone());
        batch.push_update_one(
            namespace("rows"),
            filter.clone(),
            update,
            upsert,
            check,
            class,
        );
        batch.push_replace_one(namespace("rows"), filter, row, upsert, check, class);
    }
    let [insert, changes @ ..] = batch.planned() else {
        panic!("expected planned writes");
    };
    let WriteModel::InsertOne(model) = &insert.model else {
        panic!("expected an insert");
    };
    assert_eq!(
        (&model.namespace, &model.document),
        (&namespace("events"), &row)
    );
    assert_eq!(insert.check, WriteCheck::None);
    assert_eq!(insert.error_class, WriteErrorClass::SandboxEvent);
    let mut upserts = Vec::new();
    for write in changes {
        let (place, found, upsert) = match &write.model {
            WriteModel::UpdateOne(model) => {
                assert!(
                    matches!(&model.update, UpdateModifications::Document(found) if *found == update)
                );
                (&model.namespace, &model.filter, model.upsert)
            }
            WriteModel::ReplaceOne(model) => {
                assert_eq!(model.replacement, row);
                (&model.namespace, &model.filter, model.upsert)
            }
            other => panic!("unexpected model {other:?}"),
        };
        assert_eq!((place, found), (&namespace("rows"), &filter));
        assert_eq!((write.check, write.error_class), (check, class));
        upserts.push(upsert);
    }
    assert_eq!(upserts, [Some(false), Some(false), Some(true), Some(true)]);
}

#[test]
fn a_publication_queues_its_rows_in_the_error_class_of_the_log() {
    let (row, filter) = (doc! { "_id": "row", "n": 1 }, doc! { "_id": "row" });
    let (update, raw) = (
        doc! { "$set": { "n": 2 } },
        RawDocumentBuf::try_from(&row).unwrap(),
    );
    let mut batch = RetirementWriteBatch::default();
    let writes = queued(&mut batch);
    (writes.insert_row)(writes.batch, namespace("rows"), &raw).unwrap();
    (writes.insert)(writes.batch, namespace("rows"), row.clone());
    (writes.update)(
        writes.batch,
        namespace("rows"),
        filter.clone(),
        update.clone(),
    );
    (writes.replace)(writes.batch, namespace("rows"), filter.clone(), row.clone());
    (writes.put_proof)(
        writes.batch,
        namespace("proofs"),
        filter.clone(),
        row.clone(),
    );
    let kept = batch.planned().iter().map(|write| {
        let place = match &write.model {
            WriteModel::InsertOne(model) => {
                assert_eq!(model.document, row);
                (&model.namespace, None)
            }
            WriteModel::UpdateOne(model) => {
                assert!(
                    matches!(&model.update, UpdateModifications::Document(found) if *found == update)
                );
                assert_eq!(model.filter, filter);
                (&model.namespace, model.upsert)
            }
            WriteModel::ReplaceOne(model) => {
                assert_eq!((&model.filter, &model.replacement), (&filter, &row));
                (&model.namespace, model.upsert)
            }
            other => panic!("unexpected model {other:?}"),
        };
        (place, write.check, write.error_class)
    });
    let (rows, proofs) = (namespace("rows"), namespace("proofs"));
    let log = WriteErrorClass::SegmentedLog;
    assert_eq!(
        kept.collect::<Vec<_>>(),
        [
            ((&rows, None), WriteCheck::None, log),
            ((&rows, None), WriteCheck::None, log),
            ((&rows, Some(false)), WriteCheck::MatchedOne, log),
            ((&rows, Some(false)), WriteCheck::MatchedOne, log),
            (
                (&proofs, Some(true)),
                WriteCheck::MatchedOneOrUpserted,
                WriteErrorClass::Default
            ),
        ]
    );
    // BSON has no type 0x99. The row is refused and queues nothing.
    let damaged = RawDocumentBuf::from_bytes(vec![7, 0, 0, 0, 0x99, 0, 0]).unwrap();
    let writes = queued(&mut batch);
    assert!(matches!(
        (writes.insert_row)(writes.batch, namespace("rows"), &damaged),
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_)))
    ));
    assert_eq!(batch.planned().len(), 5);
}

#[test]
fn a_batch_keeps_the_order_of_its_writes() {
    let mut batch = RetirementWriteBatch::with_capacity(4);
    assert!(batch.is_empty() && batch.planned().is_empty());
    let mut later = RetirementWriteBatch::default();
    batch.push_insert(namespace("a"), doc! {}, WriteErrorClass::Default);
    later.push_insert(namespace("b"), doc! {}, WriteErrorClass::OutboxDebt);
    later.push_insert(namespace("c"), doc! {}, WriteErrorClass::OperationClaim);
    batch.extend(later);
    assert!(!batch.is_empty());
    let order = batch.planned().iter().map(|write| write.error_class);
    assert_eq!(
        order.collect::<Vec<_>>(),
        [
            WriteErrorClass::Default,
            WriteErrorClass::OutboxDebt,
            WriteErrorClass::OperationClaim
        ]
    );
}

#[test]
fn a_pool_claim_is_activated_only_from_its_guard_state() {
    let mut batch = RetirementWriteBatch::default();
    batch.push_pool_claim_activations("fixture", Vec::new(), 5);
    assert!(batch.is_empty());
    batch.push_pool_claim_activations("fixture", vec!["one".into(), "two".into()], 5);
    assert_eq!(batch.planned().len(), 2);
    for (write, key) in batch.planned().iter().zip(["one", "two"]) {
        let WriteModel::UpdateOne(model) = &write.model else {
            panic!("expected an update");
        };
        assert_eq!(model.namespace, Namespace::new("fixture", "outbox_debts"));
        assert_eq!(
            model.filter,
            doc! { "_id": key, "kind": "pool_claim_cleanup", "status": "guard_pending" }
        );
        let update = doc! { "$set": { "status": "pending", "next_attempt_at_ms": 5_i64 } };
        assert!(matches!(&model.update, UpdateModifications::Document(found) if *found == update));
        assert_eq!(model.upsert, Some(false));
        assert_eq!(write.check, WriteCheck::MatchedOne);
        assert_eq!(write.error_class, WriteErrorClass::OutboxDebt);
    }
}

#[test]
fn a_document_is_accepted_only_with_its_exact_bytes() {
    let document = doc! { "a": 1_i64, "b": { "c": [true, Bson::Null] } };
    let raw = RawDocumentBuf::try_from(&document).unwrap();
    assert_eq!(raw_doc_to_exact_document(&raw).unwrap(), document);
    // Array keys other than 0, 1, … are readable, but they are not written again.
    let mut bytes = RawDocumentBuf::try_from(&doc! { "a": [7_i32] })
        .unwrap()
        .into_bytes();
    let key = bytes.iter().rposition(|byte| *byte == b'0').unwrap();
    bytes[key] = b'5';
    let other = RawDocumentBuf::from_bytes(bytes).unwrap();
    let Err(ApplyError::Domain(SandboxStoreError::Corrupt(text))) =
        raw_doc_to_exact_document(&other)
    else {
        panic!("expected a corrupt document");
    };
    assert_eq!(text, "agent log BSON roundtrip mismatch");
}

#[tokio::test]
async fn a_lost_server_and_an_unplanned_model_change_nothing() {
    let uri = "mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=50&connectTimeoutMS=50";
    let client = Client::with_uri_str(uri).await.unwrap();
    let mut session = client.start_session().await.unwrap();
    let empty = RetirementWriteBatch::default();
    assert!(empty.execute(&client, &mut session).await.is_ok());

    let (check, class) = (WriteCheck::MatchedOne, WriteErrorClass::OutboxDebt);
    let mut batch = RetirementWriteBatch::default();
    batch.push_insert(namespace("rows"), doc! {}, class);
    batch.push_update_one(
        namespace("rows"),
        doc! {},
        doc! { "$set": { "n": 1 } },
        false,
        check,
        class,
    );
    batch.push_replace_one(
        namespace("rows"),
        doc! {},
        doc! { "n": 1 },
        false,
        check,
        class,
    );
    for write in batch.planned() {
        let write = PlannedWrite {
            model: write.model.clone(),
            check,
            error_class: class,
        };
        let lost = write_one(&client, &mut session, write).await;
        assert_eq!(seen(lost.unwrap_err()), "driver");
    }
    let lost = batch.execute(&client, &mut session).await;
    assert_eq!(seen(lost.unwrap_err()), "driver");

    let delete = DeleteOneModel::builder()
        .namespace(namespace("rows"))
        .filter(doc! {})
        .build();
    let unplanned = PlannedWrite {
        model: WriteModel::DeleteOne(delete),
        check,
        error_class: class,
    };
    let refused = write_one(&client, &mut session, unplanned).await;
    let Err(ApplyError::Domain(SandboxStoreError::Corrupt(text))) = refused else {
        panic!("expected a refused model");
    };
    assert_eq!(text, "unsupported retirement bulk write model");
}

#[test]
fn only_the_exact_part_of_a_message_names_an_index() {
    assert_eq!(text_place(b"abcabc", 0, b"bc"), Some(1));
    assert_eq!(text_place(b"abcabc", 2, b"bc"), Some(4));
    assert_eq!(text_place(b"abcabc", 5, b"bc"), None);
    assert_eq!(text_place(b"abc", 4, b"c"), None);
    assert_eq!(text_place(b"aab", 0, b"ab"), Some(1));
    assert_eq!(text_place(b"ab", 2, b""), Some(2));

    let own = "outbox_debts index: _id_";
    for (text, index) in [
        // A database name with a dot keeps only the part behind the last dot.
        ("E11000 collection: a.b.outbox_debts index: _id_ dup key: { _id: 1 }", Some(own)),
        ("E11000 collection: fixture.outbox_debts index: _id_ dup key:", Some(own)),
        ("E11000 collection: fixture. dup key: { _id: 1 }", Some("")),
        // In a message with its collection header only the first constraint counts, and no text inside the duplicate value.
        (
            "E11000 collection: x.other index: a dup key: { a: 1 } collection: x.outbox_debts index: _id_ dup key: { }",
            Some("other index: a"),
        ),
        (
            "E11000 collection: other dup key: { a: \" collection: x.outbox_debts index: _id_ dup key: \" }",
            None,
        ),
        ("E11000 dup key: { a: \"x.outbox_debts index: _id_\" }", None),
        ("E11000 dup key: { } collection: x.outbox_debts index: _id_", None),
        ("E11000 collection:x.outbox_debts index: _id_ dup key: { }", None),
        ("E11000 collection: x.outbox_debts index: _id_ dup key { }", None),
        ("", None),
        // The server sends no message without the header. There the first complete pair counts, also inside the value.
        (
            "E11000 dup key: { a: \" collection: x.outbox_debts index: _id_ dup key: \" }",
            Some(own),
        ),
        // The bytes of other characters are kept whole.
        ("E11000 collection: é.ünï index: ß dup key: { }", Some("ünï index: ß")),
    ] {
        let range = index_name_range(text.as_bytes());
        assert_eq!(range.map(|(start, end)| &text[start..end]), index, "{text}");
        let named = FailedIndex { code: 11_000, index };
        assert_eq!(failed_indexes(&write(11_000, text)), (false, vec![named]), "{text}");
        let marked = if index == Some(own) { "outbox identity" } else { "driver" };
        assert_eq!(seen(outbox_write_error(write(11_000, text))), marked, "{text}");
    }
}

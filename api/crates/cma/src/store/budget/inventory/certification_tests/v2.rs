use super::super::{mongo_tests::fixture::Fixture, Limits, Value};
use super::*;

fn debit(source: &str, units: i64) -> Document {
    doc! {"source": source, "units": units, "at": 86400_i64, "owner_day": 1_i64}
}

fn receipt(input: i64) -> Document {
    fixture(doc! {"state": "pending_terminal"}, input, false)
        .get_document("record")
        .unwrap()
        .get_document("certification")
        .unwrap()
        .get_document("receipt")
        .unwrap()
        .clone()
}

fn row(outcome: Document, settled: bool, final_units: Option<i64>) -> Document {
    let mut row = legacy_row();
    let parent = row.get_document_mut("record").unwrap();
    parent.insert(
        "certification",
        doc! {"version": 2_i64, "cohort": "fixture-cohort", "scope": "main_execution", "outcome": outcome},
    );
    let reservation = parent.get_document_mut("reservation").unwrap();
    reservation.insert("settled", settled);
    if let Some(units) = final_units {
        reservation.extend(doc! {
            "observed": units, "final_usage_known": true, "final_model_calls": 1_i64,
        });
    }
    row
}

fn awaiting() -> Document {
    row(
        doc! {"state": "settled_awaiting_receipt", "debit": debit("conservative", 100)},
        true,
        None,
    )
}

#[test]
fn canonical_reader_preserves_each_v2_state() {
    let states = [
        row(doc! {"state": "enrolled_uncertified"}, false, None),
        awaiting(),
        row(
            doc! {"state": "pending_terminal", "receipt": receipt(4)},
            false,
            None,
        ),
        row(
            doc! {"state": "applied", "receipt": receipt(4), "debit": debit("conservative", 100),
            "correction": -90_i64},
            true,
            Some(10),
        ),
        row(
            doc! {"state": "applied", "receipt": receipt(114), "debit": debit("conservative", 100),
            "correction": 20_i64},
            true,
            Some(120),
        ),
        row(
            doc! {"state": "applied", "receipt": receipt(4), "debit": debit("certified", 10),
            "correction": 0_i64},
            true,
            Some(10),
        ),
        row(
            doc! {"state": "refused_conflict", "receipt": receipt(0)},
            false,
            None,
        ),
        row(
            doc! {"state": "refused_conflict", "receipt": receipt(0), "debit": debit("conservative", 100)},
            true,
            None,
        ),
    ];
    for document in states {
        let saved = parent_view::read(&document).unwrap();
        let serialized = mongodb::bson::serialize_to_document(&saved).unwrap();
        assert_eq!(&serialized, document.get_document("record").unwrap());
        assert!(decode::<TurnRecord>(&document).is_err());
    }
}

#[test]
fn canonical_reader_rejects_invalid_v2_state_and_identity() {
    for invalid_outcome in [
        doc! {"state": "enrolled_uncertified"},
        doc! {"state": "settled_awaiting_receipt", "debit": debit("certified", 100)},
        doc! {"state": "settled_awaiting_receipt", "debit": debit("conservative", 99)},
        doc! {"state": "settled_awaiting_receipt",
        "debit": {"source": "conservative", "units": 100_i64, "at": 86400_i64, "owner_day": 0_i64}},
        doc! {"state": "settled_awaiting_receipt", "debit": debit("conservative", 100),
        "receipt": receipt(4)},
        doc! {"state": "settled_awaiting_receipt", "debit": Bson::Null},
        doc! {"state": "pending_terminal", "receipt": receipt(4)},
        doc! {"state": "applied", "receipt": receipt(4), "debit": debit("conservative", 100),
        "correction": -90_i64},
        doc! {"state": "refused_conflict", "receipt": receipt(0), "debit": Bson::Null},
    ] {
        assert!(parent_view::read(&row(invalid_outcome, true, None)).is_err());
    }
    let conflicted = row(
        doc! {"state": "refused_conflict", "receipt": receipt(0), "debit": Bson::Null},
        false,
        None,
    );
    assert!(parent_view::read(&conflicted).is_err());
    for outcome in [
        doc! {"state": "enrolled_uncertified"},
        doc! {"state": "refused_conflict", "receipt": receipt(0)},
    ] {
        let mut underfunded = row(outcome, false, None);
        underfunded
            .get_document_mut("record")
            .unwrap()
            .get_document_mut("reservation")
            .unwrap()
            .insert("reserved_units", 6_i64);
        assert!(parent_view::read(&underfunded).is_err());
    }
    for mutation in [
        doc! {"version": 3},
        doc! {"scope": "auxiliary_execution"},
        doc! {"cohort": " "},
        doc! {"unknown": true},
    ] {
        let mut invalid = awaiting();
        invalid
            .get_document_mut("record")
            .unwrap()
            .get_document_mut("certification")
            .unwrap()
            .extend(mutation);
        assert!(parent_view::read(&invalid).is_err());
    }
    for mutation in [
        doc! {"owner": "wrong"},
        doc! {"agent_id": "wrong"},
        doc! {"turn_sequence": 3_i64},
        doc! {"runtime_generation": 2_i64},
        doc! {"digest": "invalid"},
    ] {
        let mut bad_receipt = receipt(4);
        bad_receipt.extend(mutation);
        assert!(parent_view::read(&row(
            doc! {"state": "pending_terminal", "receipt": bad_receipt},
            false,
            None,
        ))
        .is_err());
    }
    let mut invalid = awaiting();
    invalid.insert("_id", "turn:agent:3");
    assert!(parent_view::read(&invalid).is_err());
    invalid.insert("_id", KEY);
    invalid
        .get_document_mut("record")
        .unwrap()
        .insert("runtime_generation", 0_i64);
    assert!(parent_view::read(&invalid).is_err());

    let mut invalid = awaiting();
    let parent = invalid.get_document_mut("record").unwrap();
    parent.remove("period_start");
    parent.insert("period_shard", 0_i32);
    assert!(parent_view::read(&invalid).is_err());
    let parent = invalid.get_document_mut("record").unwrap();
    parent.insert("period_start", 0_i64);
    parent.insert(
        "period_shard",
        i32::from(super::super::super::counters::COUNT),
    );
    assert!(parent_view::read(&invalid).is_err());
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn inventory_projects_unresolved_v2_and_counts_settled_v2() {
    let fixture = Fixture::new().await;
    let unresolved = row(
        doc! {"state": "pending_terminal", "receipt": receipt(4)},
        false,
        None,
    );
    fixture.budget().insert_one(&unresolved).await.unwrap();
    let report = fixture.observe(Limits::default(), &()).await.unwrap();
    let body: Value = serde_json::from_slice(report.bytes()).unwrap();
    assert_eq!(body["selected"], 1);
    assert_eq!(body["settled"], 0);
    let saved = &body["unresolved"][0]["saved"];
    assert_eq!(saved["certification"]["version"], "2");
    assert_eq!(
        saved["certification"]["outcome"]["state"],
        "pending_terminal"
    );
    assert_eq!(
        saved["certification"]["outcome"]["receipt"]["model_calls"],
        "1"
    );

    let applied = row(
        doc! {"state": "applied", "receipt": receipt(4), "debit": debit("conservative", 100),
        "correction": -90_i64},
        true,
        Some(10),
    );
    for settled in [awaiting(), applied] {
        fixture
            .budget()
            .replace_one(doc! {"_id": KEY}, &settled)
            .await
            .unwrap();
        let report = fixture.observe(Limits::default(), &()).await.unwrap();
        let body: Value = serde_json::from_slice(report.bytes()).unwrap();
        assert_eq!(body["selected"], 1);
        assert_eq!(body["settled"], 1);
        assert!(body["unresolved"].as_array().unwrap().is_empty());
        assert_eq!(
            fixture.budget().find_one(doc! {"_id": KEY}).await.unwrap(),
            Some(settled)
        );
    }
    fixture.assert_reads();
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn settled_v2_parent_survives_legacy_write() {
    let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let name = format!("cma_cert_v2_{}", uuid::Uuid::new_v4().simple());
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let pending = awaiting();
    let rows = &store.model_budget;
    rows.insert_one(legacy_row()).await.unwrap();
    let mut session = client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    let mut stale: TurnRecord = decode(
        &rows
            .find_one(doc! {"_id": KEY})
            .session(&mut session)
            .await
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    // Force an actual legacy mutation so Mongo cannot optimize away the write.
    stale.reservation.observed += 1;
    assert_eq!(
        rows.replace_one(doc! {"_id": KEY}, &pending)
            .await
            .unwrap()
            .modified_count,
        1
    );

    let error = save(&store, KEY, &stale, &mut session).await.unwrap_err();
    assert!(
        matches!(error, ApplyError::Driver(error) if crate::store::sandbox_mongo::is_transient(&error))
    );
    session.abort_guarded().await.unwrap();

    start_transaction(&mut session).await.unwrap();
    let error = save(&store, KEY, &stale, &mut session).await.unwrap_err();
    assert!(matches!(error, ApplyError::Driver(error) if is_duplicate_key(&error)));
    session.abort_guarded().await.unwrap();
    let retained = rows.find_one(doc! {"_id": KEY}).await.unwrap().unwrap();
    assert_eq!(retained, pending);
    let certified = parent_view::read(&retained).unwrap();
    let error = save(&store, "turn:agent:4", &certified, &mut session)
        .await
        .unwrap_err();
    assert!(matches!(error, ApplyError::Domain(_)));
    assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 1);
    client.database(&name).drop().await.unwrap();
}

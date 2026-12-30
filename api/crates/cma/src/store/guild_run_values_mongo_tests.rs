//! The values a turn gave, on the document of the work it holds: how they
//! are written, that every other write leaves them as they are, and what
//! is made of a document whose values cannot be read.
use super::*;

fn taken() -> GuildValues {
    GuildValues {
        required: true,
        // Nothing in a value is read as an expression.
        taken: Some(r#"{"amount":4.5,"why":"$NOW or $$ROOT"}"#.into()),
        unfit: 1,
        withheld: false,
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn values_in_a_record_are_read_and_stay_through_every_write_until_the_record_goes() {
    let (database, store) = migrated().await;
    let held = holding(&store, "gsh_a", WORKSPACE).await;
    assert_eq!(held.values, None);
    let values = taken();
    let stored = mongodb::bson::serialize_to_document(&values).unwrap();
    // As they are written: beside a fresh claim, on work that is due.
    let claim = i64::try_from(held.claim).unwrap() + 1;
    let written = doc! {"values":stored.clone(),"claim":claim,"due_at":ago(0)};
    rewrite(&database, "gsh_a", written).await;
    // A view of the record from before then writes nothing.
    assert_eq!(store.change(&held, &GuildRunChange::Kept).await, Ok(false));
    assert_eq!(store.rest(&held, Duration::ZERO, false).await, Ok(false));
    assert_eq!(store.close(&held).await, Ok(false));
    let read = store.get(&held.share_id).await.unwrap().unwrap();
    assert_eq!(read.values, Some(values.clone()));

    let mut claimed = store.claim().await.unwrap().unwrap();
    assert_eq!(claimed.values, Some(values.clone()));
    let ending = GuildRunChange::Finishing(GuildRunEnding {
        key: "end-1".into(),
        end: GuildRunEnd::Done { withheld: false },
        tokens: None,
    });
    for change in [GuildRunChange::Kept, ending] {
        assert_eq!(store.change(&claimed, &change).await, Ok(true));
        claimed = claimed.with(&change);
        let document = row(&database, "gsh_a").await.unwrap();
        assert_eq!(document.get_document("values").unwrap(), &stored);
        assert_eq!(store.get(&held.share_id).await, Ok(Some(claimed.clone())));
    }
    assert_eq!(claimed.phase, GuildRunPhase::Finishing);
    // A try the workspace gave no answer to leaves them as well, and the
    // record is kept as long as any other.
    assert_eq!(store.rest(&claimed, Duration::ZERO, true).await, Ok(true));
    let document = row(&database, "gsh_a").await.unwrap();
    assert_eq!(document.get_document("values").unwrap(), &stored);
    assert!(about(from_now(&document, "expire_at"), RUN_KEPT_SECONDS));
    let again = store.claim().await.unwrap().unwrap();
    assert_eq!(again.values, Some(values));
    assert_eq!(store.close(&again).await, Ok(true));
    assert!(row(&database, "gsh_a").await.is_none());
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_record_whose_values_cannot_be_read_is_passed_over_and_holds_up_no_other() {
    let (database, store) = migrated().await;
    let held = holding(&store, "gsh_a", WORKSPACE).await;
    let later = doc! {"required":true,"unfit":0_i64,"withheld":false,"later":1_i64};
    rewrite(&database, "gsh_a", doc! {"values":later,"due_at":ago(0)}).await;
    let read = store.get(&held.share_id).await;
    assert_eq!(read, Err(GuildShareError::Unavailable));
    assert_eq!(store.open(&work("gsh_b")).await, Ok(true));
    rewrite(&database, "gsh_b", doc! {"due_at":DateTime::now()}).await;
    let reached = store.claim().await.unwrap().unwrap();
    assert_eq!(reached.share_id.as_str(), "gsh_b");
    // The one it cannot read is left where it is for a while.
    let passed = row(&database, "gsh_a").await.unwrap();
    assert!(about(from_now(&passed, "due_at"), UNREADABLE_SECONDS));
    assert!(passed.contains_key("values"));
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn values_are_written_beside_a_fresh_claim_and_only_on_the_work_the_turn_holds() {
    let (database, store) = migrated().await;
    let read = holding(&store, "gsh_a", WORKSPACE).await;
    let before = row(&database, "gsh_a").await.unwrap();
    // A set that did not fit is counted, and nothing of it is kept.
    let unfit = GuildValues {
        required: true,
        taken: None,
        unfit: 1,
        withheld: false,
    };
    let claimed = store.record_values(&read, &unfit).await.unwrap().unwrap();
    assert_eq!(claimed.values, Some(unfit.clone()));
    assert_eq!(claimed.claim, read.claim + 1);
    let document = row(&database, "gsh_a").await.unwrap();
    let stored = document.get_document("values").unwrap();
    assert_eq!(
        stored,
        &doc! {"required":true,"unfit":1_i64,"withheld":false}
    );
    // The claim keeps a worker's round off it for as long as any claim,
    // and the record is kept as long as it was going to be.
    assert!(about(from_now(&document, "lease_until"), RUN_CLAIM_SECONDS));
    assert_eq!(document.get("expire_at"), before.get("expire_at"));
    assert_eq!(document.get("due_at"), before.get("due_at"));
    assert_eq!(store.claim().await, Ok(None));

    // Of two calls of one turn that read the same record, one writes.
    // The other is made again, against what the first wrote.
    assert_eq!(store.record_values(&read, &taken()).await, Ok(None));
    let again = store.get(&read.share_id).await.unwrap().unwrap();
    let fits = GuildValues {
        unfit: 1,
        ..taken()
    };
    let claimed = store.record_values(&again, &fits).await.unwrap().unwrap();
    assert_eq!(claimed.values, Some(fits.clone()));
    let document = row(&database, "gsh_a").await.unwrap();
    let kept = document.get_document("values").unwrap();
    // Nothing in a value is read as an expression.
    assert_eq!(kept.get_str("taken").ok(), fits.taken.as_deref());
    // The claim is given up, and the round that takes the record up next
    // has the values.
    assert_eq!(store.rest(&claimed, Duration::ZERO, false).await, Ok(true));
    rewrite(&database, "gsh_a", doc! {"due_at":ago(0)}).await;
    let next = store.claim().await.unwrap().unwrap();
    assert_eq!(next.values, Some(fits));
    assert_eq!(store.close(&next).await, Ok(true));

    // Nothing is written where the turn no longer holds the work as it
    // read it: other work, another time the work was given, work that is
    // being given up, was stopped, has a question open, or whose time
    // the workspace gave is over.
    let cases = [
        doc! {"ask_key":"another"},
        doc! {"run_id":"run_other"},
        doc! {"fence":8_i64},
        doc! {"phase":"finishing"},
        doc! {"halted":true},
        doc! {"question":{}},
        doc! {"held_from":ago(1000 * 3600)},
    ];
    for (case, change) in cases.into_iter().enumerate() {
        let id = format!("gsh_case{case}");
        let read = holding(&store, &id, WORKSPACE).await;
        rewrite(&database, &id, change).await;
        let before = row(&database, &id).await.unwrap();
        assert_eq!(store.record_values(&read, &unfit).await, Ok(None), "{case}");
        assert_eq!(row(&database, &id).await.unwrap(), before, "{case}");
    }
    database.drop().await.unwrap();
}

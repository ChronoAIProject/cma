//! Values are written to a record by a version that takes them from a
//! turn. This one reads them, and here it is shown what it makes of a
//! document that holds them.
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

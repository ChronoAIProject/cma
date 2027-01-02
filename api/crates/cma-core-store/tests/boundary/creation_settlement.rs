use cma_core_store::creation_settlement::{rules::*, settle_lifecycle};
use cma_core_store::stored_value::{text, StoredNull};
use mongodb::{
    bson::{doc, Bson},
    error::Error,
};

#[test]
fn string_claim_keeps_the_original_token() {
    let token = Bson::String("claim:fixture:7".into());
    assert!(matches!(
        lifecycle_settlement_route(text(Some(&token), StoredNull::IsAbsent)),
        SettlementRoute::Claimed("claim:fixture:7")
    ));
    assert!(matches!(
        lifecycle_settlement_route(text(Some(&Bson::Null), StoredNull::IsAbsent)),
        SettlementRoute::ReadPredecessor(["status", "op_lease", "lease_token", "lease_expires_at"])
    ));
    assert!(matches!(
        lifecycle_settlement_route(text(Some(&Bson::Boolean(false)), StoredNull::IsAbsent)),
        SettlementRoute::Refuse
    ));
}

#[test]
fn predecessor_requires_the_exact_claim_and_bson_expiry() {
    let current = StoredLifecycleToken::Claim(Some(("fixture-holder", 7)));
    assert!(lifecycle_predecessor_claim(
        current,
        Some("fixture-holder"),
        Some(7),
        StoredLifecycleExpiry::Date
    ));
    assert!(!lifecycle_predecessor_claim(
        current,
        Some("foreign-holder"),
        Some(7),
        StoredLifecycleExpiry::Date
    ));
    assert!(!lifecycle_predecessor_claim(
        current,
        Some("fixture-holder"),
        Some(8),
        StoredLifecycleExpiry::Date
    ));
    assert!(!lifecycle_predecessor_claim(
        current,
        Some("fixture-holder"),
        Some(7),
        StoredLifecycleExpiry::WrongType
    ));
    assert!(lifecycle_predecessor_claim(
        StoredLifecycleToken::Absent,
        None,
        None,
        StoredLifecycleExpiry::Absent
    ));
    assert!(!lifecycle_predecessor_claim(
        StoredLifecycleToken::Absent,
        None,
        None,
        StoredLifecycleExpiry::Date
    ));
}

#[tokio::test]
async fn settlement_refuses_malformed_filter_and_predecessor_coordinates() {
    use super::played_server::{page, start, take, DATABASE};

    let (client, server) = start().await;
    let operations = client.database(DATABASE).collection("lifecycles");
    let mut session = client.start_session().await.unwrap();
    let update = doc! { "$set": { "status": "failed" } };
    let result = settle_lifecycle(
        &operations,
        &mut session,
        "fixture",
        &doc! { "lease_token": false },
        &update,
        async |_, _, _, _, _, _| panic!("malformed tokens cannot reach the claimed writer"),
        |_| panic!("only a string token is parsed"),
        |message| Error::custom(message.to_owned()),
    )
    .await;
    assert_eq!(
        result
            .unwrap_err()
            .get_custom::<String>()
            .map(String::as_str),
        Some("invalid lifecycle lease token"),
    );
    assert!(take(&server).is_empty());

    for (lease, expected) in [
        (Bson::Boolean(false), "invalid lifecycle operation lease"),
        (
            Bson::Document(doc! { "holder": 7_i64, "op_fence": "bad" }),
            "invalid lifecycle lease holder",
        ),
        (
            Bson::Document(doc! { "holder": "fixture", "op_fence": 7_i32 }),
            "invalid lifecycle lease fence",
        ),
        (
            Bson::Document(doc! { "holder": Bson::Null }),
            "invalid lifecycle lease holder",
        ),
    ] {
        server.lock().unwrap().find(
            "lifecycles",
            page(vec![doc! { "status": "failed", "op_lease": lease }]),
        );
        let result = settle_lifecycle(
            &operations,
            &mut session,
            "fixture",
            &doc! { "lease_token": Bson::Null },
            &update,
            async |_, _, _, _, _, _| panic!("a legacy predecessor cannot reach the claimed writer"),
            |_| panic!("an absent token cannot be parsed"),
            |message| Error::custom(message.to_owned()),
        )
        .await;
        assert_eq!(
            result
                .unwrap_err()
                .get_custom::<String>()
                .map(String::as_str),
            Some(expected),
        );
        let commands = take(&server);
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].get_str("find").unwrap(), "lifecycles");
    }

    server.lock().unwrap().find(
        "lifecycles",
        page(vec![doc! { "status": "failed", "op_lease": Bson::Null }]),
    );
    assert!(settle_lifecycle(
        &operations,
        &mut session,
        "fixture",
        &doc! { "lease_token": Bson::Null },
        &update,
        async |_, _, _, _, _, _| panic!("a legacy predecessor cannot reach the claimed writer"),
        |_| panic!("an absent token cannot be parsed"),
        |message| Error::custom(message.to_owned()),
    )
    .await
    .unwrap());
    let commands = take(&server);
    assert_eq!(commands.len(), 2);
    assert_eq!(commands[0].get_str("find").unwrap(), "lifecycles");
    assert_eq!(commands[1].get_str("update").unwrap(), "lifecycles");
}

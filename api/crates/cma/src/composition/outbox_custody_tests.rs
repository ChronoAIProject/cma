//! A credential debt's provider proof settles only together with its exact
//! retired local custody. Ambiguous custody keeps the debt owed and every local
//! row intact; once custody is exact, one transaction removes it and settles
//! the debt, and the same claim can neither settle nor delete again.

use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn ambiguous_custody_keeps_the_debt_owed_until_exact_custody_settles_with_it() {
    let f = sealed("sbx_se7_custody_settlement").await;
    let parent = f
        .store
        .get_sandbox(&f.receipt.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    // A second generation of the same provider key makes local custody ambiguous.
    custody(&f.database)
        .await
        .seed_managed_material_fixture(&material(&parent, 2))
        .await;
    assert_eq!(f.custody_rows().await, 2);

    let outbox = f.store.outbox_debts();
    let now = DateTime::now().timestamp_millis();
    let ClaimOutcome::Claimed(claim) = outbox
        .claim_in(&f.credential, "fixture-custody-worker", now, now + 60_000)
        .await
        .unwrap()
    else {
        panic!("the sealed credential debt is claimable");
    };
    let settled = || AttemptResult::Settled {
        evidence_id: "fixture-provider-absent".into(),
    };
    let refused = outbox.finish_claim(&claim, settled(), now).await;
    assert!(
        matches!(
            refused,
            Err(WriterError::Invalid("retired credential custody authority"))
        ),
        "{refused:?}"
    );
    let owed = f.debt().await;
    assert_eq!(owed.get_str("status").unwrap(), "pending");
    assert!(owed.get("settlement").is_none());
    assert!(owed.get_document("claim").is_ok(), "the claim stays live");
    assert_eq!(
        f.custody_rows().await,
        2,
        "the aborted settlement deleted nothing"
    );
    assert_eq!(f.publish().await, RetirementPublication::Pending);

    // Only the sealed original generation remains.
    f.database
        .collection::<Document>("sandbox_credentials")
        .delete_one(doc! {"_id": format!("{}:{:020}", parent.id.as_str(), 2)})
        .await
        .unwrap();
    assert_eq!(
        outbox.finish_claim(&claim, settled(), now).await.unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    assert_eq!(f.custody_rows().await, 0);
    let row = f.debt().await;
    assert_eq!(row.get_str("status").unwrap(), "settled");
    assert_eq!(
        row.get_document("settlement")
            .unwrap()
            .get_str("evidence_id")
            .unwrap(),
        "fixture-provider-absent"
    );
    assert!(row.get("claim").is_none());
    assert_eq!(
        outbox.finish_claim(&claim, settled(), now).await.unwrap(),
        WriteDisposition::Superseded
    );
    assert!(matches!(
        f.publish().await,
        RetirementPublication::Retired { .. }
    ));
    f.server.abort();
    f.database.drop().await.unwrap();
}

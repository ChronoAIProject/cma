//! Exercise the expiry sweep against a sealed retirement in MongoDB.

use super::*;

impl Sealed {
    async fn park_for_expiry(&self, held: bool) -> Document {
        let outbox = self.store.outbox_debts();
        let now = outbox.server_time_ms().await.unwrap();
        let ClaimOutcome::Claimed(claim) = outbox
            .claim_in(
                &self.credential,
                "fixture-reauthorization",
                now,
                now + 60_000,
            )
            .await
            .unwrap()
        else {
            panic!("the sealed debt is initially claimable");
        };
        let error = crate::store::outbox_debts::AttemptError::ReauthorizationRequired;
        let outcome = if held {
            AttemptResult::Hold { error }
        } else {
            AttemptResult::Retry {
                error,
                next_attempt_at_ms: now + 10,
            }
        };
        assert_eq!(
            outbox.finish_claim(&claim, outcome, now).await.unwrap(),
            WriteDisposition::Applied(OutboxStatus::Pending)
        );
        self.debt().await
    }

    async fn expiry_pass(&self) -> usize {
        self.store
            .outbox_debts()
            .settle_expired_credentials(
                &[self.credential.shard_id],
                |shard| shard == self.credential.shard_id,
                &mut None,
                32,
            )
            .await
            .unwrap()
    }

    async fn assert_expiry_settled(self, parked: &Document) {
        let settled = self.debt().await;
        assert_eq!(settled.get_str("status").unwrap(), "settled");
        assert!(settled.get("claim").is_none() && settled.get("hold").is_none());
        for field in ["attempts", "claim_revision", "payload", "op_fence"] {
            assert_eq!(settled.get(field), parked.get(field), "{field}");
        }
        let settlement = settled.get_document("settlement").unwrap();
        let evidence = settlement.get_str("evidence_id").unwrap();
        assert!(evidence.starts_with("credential-expiry:"));
        let receipt = settlement.get_document("credential_expiry").unwrap();
        let key = receipt.get_document("key").unwrap();
        assert_eq!(key.get_str("provider_key_id").unwrap(), ISSUED);
        assert_eq!(
            key.get_str("provider_identity").unwrap(),
            self.issuer.provider_identity()
        );
        let issuance = receipt.get_document("issuance").unwrap();
        assert_eq!(issuance.get_str("mint_op_id").unwrap(), MINT);
        assert_eq!(issuance.get_str("request_digest").unwrap(), DIGEST);
        assert_eq!(issuance.get_i64("generation").unwrap(), 1);
        let checked = settlement.get_i64("at_ms").unwrap();
        assert!(checked >= receipt.get_i64("observed_at_ms").unwrap());
        assert!(checked - receipt.get_i64("expiry_upper_bound_ms").unwrap() >= 3_900_000);
        assert_eq!(self.custody_rows().await, 0);
        assert_eq!(self.ledger.requests.load(Ordering::SeqCst), 0);
        assert!(matches!(
            self.publish().await,
            RetirementPublication::Retired { .. }
        ));
        self.server.abort();
        self.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_expiry_worker_closes_old_held_debt_without_owner() {
    let f = seal_with_expiry("sbx_fixture_expiry_old", None, Some(24 * 60)).await;
    let held = f.park_for_expiry(true).await;
    let owner = Arc::new(Callback::default());
    let running = start(&f, owner.clone(), false);
    f.await_debt(|row| row.get_str("status").unwrap() == "settled")
        .await;
    running.stop().await;
    assert_eq!(owner.asked.load(Ordering::SeqCst), 0);
    f.assert_expiry_settled(&held).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_expiry_keeps_custody_at_sixty_four_minutes() {
    let f = seal_with_expiry("sbx_fixture_expiry_64", None, Some(64)).await;
    let held = f.park_for_expiry(true).await;
    assert_eq!(f.expiry_pass().await, 0);
    assert_eq!(f.debt().await, held);
    assert_eq!(f.custody_rows().await, 1);
    assert_eq!(f.ledger.requests.load(Ordering::SeqCst), 0);
    assert_eq!(f.publish().await, RetirementPublication::Pending);
    f.server.abort();
    f.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_expiry_settles_retrying_debt_at_sixty_six_minutes() {
    let f = seal_with_expiry("sbx_fixture_expiry_66", None, Some(66)).await;
    let parked = f.park_for_expiry(false).await;
    assert!(parked.get("hold").is_none());
    assert_eq!(f.expiry_pass().await, 1);
    f.assert_expiry_settled(&parked).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_expiry_without_bound_uses_ordinary_revocation() {
    let f = seal_with_expiry("sbx_fixture_expiry_missing", None, None).await;
    let parked = f.park_for_expiry(false).await;
    assert_eq!(f.expiry_pass().await, 0);
    assert_eq!(f.debt().await, parked);
    assert_eq!(f.custody_rows().await, 1);
    let running = start(&f, Arc::new(Grants), true);
    let row = f
        .await_debt(|row| row.get_str("status").unwrap() == "settled")
        .await;
    running.stop().await;
    assert!(!row
        .get_document("settlement")
        .unwrap()
        .contains_key("credential_expiry"));
    assert_eq!(physical_revokes(&f.ledger), 1);
    f.assert_retired().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_expiry_two_workers_commit_custody_once() {
    let f = seal_with_expiry("sbx_fixture_expiry_race", None, Some(90)).await;
    let parked = f.park_for_expiry(false).await;
    let outbox = f.store.outbox_debts();
    let now = outbox.server_time_ms().await.unwrap();
    let due_at = parked.get_i64("next_attempt_at_ms").unwrap();
    let now = if now < due_at {
        // The direct attempt owns its ordinary retry time.
        tokio::time::sleep(Duration::from_millis((due_at - now) as u64)).await;
        outbox.server_time_ms().await.unwrap()
    } else {
        now
    };
    let due = outbox
        .due_in(&[f.credential.shard_id], now, 8)
        .await
        .unwrap();
    assert_eq!(due.len(), 1);
    let ClaimOutcome::Claimed(claim) = outbox
        .claim_in(&due[0], "fixture-live-revocation", now, now + 60_000)
        .await
        .unwrap()
    else {
        panic!("the ordinary worker takes the live claim");
    };
    let leased = f.debt().await;
    assert_eq!(f.expiry_pass().await, 0);
    assert_eq!(f.debt().await, leased);
    assert_eq!(f.custody_rows().await, 1);
    let error = crate::store::outbox_debts::AttemptError::ReauthorizationRequired;
    assert_eq!(
        outbox
            .finish_claim(&claim, AttemptResult::Hold { error }, now)
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Pending)
    );
    let held = f.debt().await;
    assert_eq!(
        held.get_i64("claim_revision").unwrap(),
        parked.get_i64("claim_revision").unwrap() + 1
    );
    let (first, second) = tokio::join!(f.expiry_pass(), f.expiry_pass());
    assert_eq!(first + second, 1);
    let winner = f.debt().await;
    assert_eq!(f.expiry_pass().await, 0);
    assert_eq!(f.debt().await, winner);

    // Readers must require the expiry receipt even though the transaction
    // already removed the material and kept the evidence ID.
    let filter = doc! {"_id": &f.credential.debt_key};
    f.rows()
        .update_one(
            filter.clone(),
            doc! {"$unset": {"settlement.credential_expiry": ""}},
        )
        .await
        .unwrap();
    assert_eq!(f.publish().await, RetirementPublication::Pending);
    f.rows()
        .update_one(
            filter,
            doc! {"$set": {"settlement": winner.get_document("settlement").unwrap()}},
        )
        .await
        .unwrap();
    let parent = f
        .database
        .collection::<Document>("sandboxes")
        .find_one(doc! {"_id": f.receipt.sandbox_id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(parent.get_i64("retirement_custody_fence").unwrap(), 1);
    f.assert_expiry_settled(&held).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_expiry_losing_shard_before_write_rolls_back_custody_and_advances_page() {
    let f = seal_with_expiry("sbx_fixture_expiry_shard_lost", None, Some(90)).await;
    let held = f.park_for_expiry(true).await;
    let outbox = f.store.outbox_debts();
    let mut cursor = None;
    let observations = AtomicUsize::new(0);
    let settled = outbox
        .settle_expired_credentials(
            &[f.credential.shard_id],
            |shard| {
                assert_eq!(shard, f.credential.shard_id);
                // The page and pre-fence checks pass. The post-finalization
                // check stops the debt update and aborts the transaction.
                observations.fetch_add(1, Ordering::SeqCst) < 2
            },
            &mut cursor,
            1,
        )
        .await
        .unwrap();
    assert_eq!(observations.load(Ordering::SeqCst), 3);
    assert_eq!(settled, 0);
    assert_eq!(cursor.as_deref(), Some(f.credential.debt_key.as_str()));
    assert_eq!(f.debt().await, held);
    assert_eq!(f.custody_rows().await, 1);
    let parent = f
        .database
        .collection::<Document>("sandboxes")
        .find_one(doc! {"_id": f.receipt.sandbox_id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert!(parent.get("retirement_custody_fence").is_none());

    let settled = outbox
        .settle_expired_credentials(
            &[f.credential.shard_id],
            |_| panic!("the full page cursor excludes its last examined row"),
            &mut cursor,
            1,
        )
        .await
        .unwrap();
    assert_eq!(settled, 0);
    assert_eq!(cursor, None);
    assert_eq!(f.expiry_pass().await, 1);
    f.assert_expiry_settled(&held).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_expiry_requires_the_accepted_mint() {
    let f = seal_with_expiry("sbx_fixture_expiry_other_mint", None, Some(90)).await;
    let held = f.park_for_expiry(true).await;
    let replaced = f
        .database
        .collection::<Document>("sandbox_credential_issuance")
        .update_one(
            doc! {"_id": f.receipt.sandbox_id.as_str()},
            doc! {"$set": {"record.identity.request_digest": "d".repeat(64)}},
        )
        .await
        .unwrap();
    assert_eq!(replaced.modified_count, 1);
    assert_eq!(f.expiry_pass().await, 0);
    assert_eq!(f.debt().await, held);
    assert_eq!(f.custody_rows().await, 1);
    assert_eq!(f.publish().await, RetirementPublication::Pending);
    f.server.abort();
    f.database.drop().await.unwrap();
}

use super::*;

fn initial_watch(settled_at_ms: i64) -> Document {
    encode_initial_watch(
        &LateMintWatchHandoff {
            targets: vec![LateMintWatchTarget {
                mint_op_id: "fixture-mint".into(),
                provider_identity: "fixture-provider".into(),
                request_digest: "a".repeat(64),
            }],
            initial_delay_ms: 10,
            horizon_ms: 100,
        },
        settled_at_ms,
    )
    .unwrap()
}

#[test]
fn writer_shaped_late_mint_watch_refuses_partial_claim_authority() {
    let initial = initial_watch(1_000);
    let mut row = doc! {
        "_id": "fixture-debt", "sandbox_id": "fixture-sandbox",
        "owner_id": "fixture-owner", "shard_id": 1, LATE_MINT_WATCH_FIELD: initial.clone(),
    };
    assert_eq!(decode_watch_candidate(&row).unwrap().claim_revision, None);

    let mut claimed = initial;
    claimed.insert("claim_revision", 1_i64);
    claimed.insert(
        "claim",
        doc! {"member": "fixture-holder", "lease_until_ms": 1_030_i64},
    );
    row.insert(LATE_MINT_WATCH_FIELD, claimed.clone());
    assert_eq!(
        decode_watch_candidate(&row).unwrap().claim_revision,
        Some(1)
    );

    let mut released = claimed.clone();
    released.remove("claim");
    released.insert("attempts", 1_i64);
    row.insert(LATE_MINT_WATCH_FIELD, released.clone());
    assert_eq!(
        decode_watch_candidate(&row).unwrap().claim_revision,
        Some(1)
    );

    released.remove("claim_revision");
    row.insert(LATE_MINT_WATCH_FIELD, released);
    assert!(matches!(
        decode_watch_candidate(&row),
        Err(WriterError::Invalid("watch claim revision missing"))
    ));

    for field in ["claim_revision", "member", "lease_until_ms"] {
        let mut malformed = claimed.clone();
        if field == "claim_revision" {
            malformed.remove(field);
        } else {
            malformed.get_document_mut("claim").unwrap().remove(field);
        }
        row.insert(LATE_MINT_WATCH_FIELD, malformed);
        assert!(matches!(
            decode_watch_candidate(&row),
            Err(WriterError::Invalid(_))
        ));
    }
}

mod mongo {
    use super::*;

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn late_mint_patrol_excludes_malformed_claims_before_the_page_limit() {
        let (client, name, _) =
            crate::store::sandbox_maintenance::mongo_integration_tests::database().await;
        let db = client.database(&name);
        let store = OutboxDebtStore::new(&db);
        let now = store.server_time_ms().await.unwrap();
        let sandbox = "fixture-page-boundary";
        let shard = layer2_core::sandbox_shard_id(sandbox);
        let target = mongodb::bson::serialize_to_document(&CredentialTarget::Mint {
            mint_op_id: "fixture-mint".into(),
            provider_identity: "fixture-provider".into(),
            request_digest: "a".repeat(64),
        })
        .unwrap();
        let row = |id: &str, watch: Document| {
            doc! {
                "_id": id, "debt_key": id, "kind": CREDENTIAL.as_str(),
                "resource_kind": "sandbox", "resource_id": sandbox, "sandbox_id": sandbox,
                "owner_id": "fixture-owner", "shard_id": i32::from(shard),
                "op_id": "fixture-mint-retirement", "op_fence": 1_i64,
                "status": "settled", "created_at_ms": now - 3_000,
                "pending_activated_at_ms": now - 3_000, "next_attempt_at_ms": now - 2_000,
                "attempts": 1_i64, "payload": {"targets": [&target]},
                "settlement": {"at_ms": now - 2_000, "evidence_id": "fixture-settlement"},
                LATE_MINT_WATCH_FIELD: watch,
            }
        };
        let mut expired = initial_watch(now - 2_000);
        expired.insert("claim_revision", 1_i64);
        expired.insert(
            "claim",
            doc! {"member": "fixture-holder", "lease_until_ms": now - 1_000},
        );
        let mut missing_revision = expired.clone();
        missing_revision.remove("claim_revision");
        let mut missing_member = expired.clone();
        missing_member
            .get_document_mut("claim")
            .unwrap()
            .remove("member");
        let with_member = |member: Bson| {
            let mut malformed = expired.clone();
            malformed
                .get_document_mut("claim")
                .unwrap()
                .insert("member", member);
            malformed
        };
        let blank_member = with_member(Bson::String("　 ".into()));
        let malformed_member = with_member(Bson::Int32(7));
        let control_member = with_member(Bson::String("holder\n".into()));
        let mut exhausted_revision = expired.clone();
        exhausted_revision.insert("claim_revision", i64::MAX);
        let mut rescheduled_without_revision = initial_watch(now - 2_000);
        rescheduled_without_revision.insert("attempts", 1_i64);
        let mut expired_reclaim = expired;
        expired_reclaim.insert("next_patrol_at_ms", now - 20);
        store
            .rows
            .insert_many([
                row("01-missing-revision", missing_revision),
                row("02-missing-member", missing_member),
                row("03-blank-member", blank_member),
                row("04-wrong-member-type", malformed_member),
                row("05-control-member", control_member),
                row("06-exhausted-revision", exhausted_revision),
                row(
                    "06-rescheduled-missing-revision",
                    rescheduled_without_revision,
                ),
                row("07-expired-valid-claim", expired_reclaim),
                row("08-initial-valid-watch", initial_watch(now - 29)),
            ])
            .await
            .unwrap();

        let due = store
            .due_late_mint_watches_in(&[shard], now, 2)
            .await
            .unwrap();
        let ids: Vec<_> = due.iter().map(|watch| watch.debt_key.as_str()).collect();
        assert_eq!(ids, ["07-expired-valid-claim", "08-initial-valid-watch"]);
        let claim = store
            .claim_late_mint_watch(&due[0], "fixture-successor", now, now + 30_000)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(claim.revision, 2);
        db.drop().await.unwrap();
    }
}

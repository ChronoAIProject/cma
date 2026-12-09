use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn promotion_preserves_a_possibly_dispatched_legacy_mint() {
    let mut fixture = Fixture::new_mode("mint_legacy_promotion", false).await;
    assert!(fixture.claim.work.authority_protocol.is_none());
    let enabled = peer(&fixture.name).await.with_renewable_work(true);
    // The typed row no longer stores this historical mint discriminator.
    Kind::Sandbox
        .set(
            &enabled,
            doc! {
                "work_lease_expires_at": at(-1),
                "record.work.lease.expires_at": at(-1),
                "record.work.step": {"kind": "mint_initial_credential"},
            },
        )
        .await;
    fixture.claim = enabled
        .claim_sandbox_work(&fixture.claim.id, "participating-successor", at(0), at(15))
        .await
        .unwrap()
        .unwrap();
    fixture.store = enabled;
    let checking = fixture.issue(1);
    let request = fixture.peer.next().await;
    assert_eq!(request.method, axum::http::Method::GET);
    assert_eq!(request.uri.path(), "/api/v1/api-keys");
    request.json(json!([]));
    assert!(matches!(
        checking.await.unwrap().unwrap(),
        Err(CredentialError::Uncertain)
    ));
    for generation in [2, 8, 1] {
        assert!(matches!(
            fixture.issue(generation).await.unwrap().unwrap(),
            Err(CredentialError::Uncertain)
        ));
    }
    let intent = fixture
        .custody
        .issuance(&fixture.claim)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        intent.identity,
        crate::sandbox::IssuanceIdentity::LegacyUnobserved
    );
    assert_eq!(fixture.peer.count_route("POST", "/api/v1/api-keys"), 0);
    assert_eq!(fixture.peer.count(), 1);
    // Removing the aggregate cannot erase the obligation or the rollback floor.
    fixture
        .store
        .sandboxes
        .delete_one(doc! {"_id":fixture.claim.id.as_str()})
        .await
        .unwrap();
    assert!(fixture
        .custody
        .requires_no_resend(&fixture.claim)
        .await
        .unwrap());
    assert_eq!(
        fixture.custody.issuance(&fixture.claim).await.unwrap(),
        Some(intent)
    );
    let floor = fixture
        .client
        .database(&fixture.name)
        .collection::<Document>("sandbox_credentials")
        .find_one(doc! {"_id":"ordinary-work-writer-floor-v1"})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(floor.get_i64("document_schema_version").unwrap(), 3);
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn intervening_ordinary_claim_and_metadata_save_preserve_legacy_mint_evidence() {
    let mut fixture = Fixture::new_mode("mint_legacy_intervening", false).await;
    assert!(fixture.claim.work.authority_protocol.is_none());
    let off = peer(&fixture.name).await.with_renewable_work(false);
    let enabled = peer(&fixture.name).await.with_renewable_work(true);
    let sandboxes = fixture
        .client
        .database(&fixture.name)
        .collection::<Document>("sandboxes");
    let issuance_rows = fixture
        .client
        .database(&fixture.name)
        .collection::<Document>("sandbox_credential_issuance");
    let step = doc! {"kind": "mint_initial_credential"};
    Kind::Sandbox
        .set(
            &off,
            doc! {
                "work_lease_expires_at": at(-1),
                "record.work.lease.expires_at": at(-1),
                "record.work.step": &step,
            },
        )
        .await;

    let mut ordinary = off
        .claim_sandbox_work(&fixture.claim.id, "ordinary-successor", at(0), at(15))
        .await
        .unwrap()
        .unwrap();
    assert!(ordinary.work.authority_protocol.is_none());
    let after_claim = sandboxes
        .find_one(doc! {"_id": fixture.claim.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        after_claim
            .get_document("record")
            .unwrap()
            .get_document("work")
            .unwrap()
            .get_document("step")
            .unwrap(),
        &step
    );
    assert_eq!(issuance_rows.count_documents(doc! {}).await.unwrap(), 0);

    let expected_revision = ordinary.revision;
    ordinary.name = "renamed-before-promotion".into();
    ordinary.revision += 1;
    ordinary.updated_at = at(0);
    off.save_sandbox(expected_revision, ordinary.clone())
        .await
        .unwrap();
    let after_save = sandboxes
        .find_one(doc! {"_id": fixture.claim.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        after_save.get_str("name").unwrap(),
        "renamed-before-promotion"
    );
    assert_eq!(
        after_save
            .get_document("record")
            .unwrap()
            .get_document("work")
            .unwrap()
            .get_document("step")
            .unwrap(),
        &step
    );
    assert_eq!(issuance_rows.count_documents(doc! {}).await.unwrap(), 0);

    Kind::Sandbox
        .set(
            &enabled,
            doc! {
                "work_lease_expires_at": at(-1),
                "record.work.lease.expires_at": at(-1),
            },
        )
        .await;
    fixture.claim = enabled
        .claim_sandbox_work(&fixture.claim.id, "participating-successor", at(0), at(15))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(fixture.claim.name, "renamed-before-promotion");
    assert_eq!(
        fixture.claim.work.authority_protocol,
        Some(layer2_core::sandbox::store::WorkAuthorityProtocol::RenewedV1)
    );
    let after_promotion = sandboxes
        .find_one(doc! {"_id": fixture.claim.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        after_promotion.get_i64("document_schema_version").unwrap(),
        3
    );
    assert!(!after_promotion
        .get_document("record")
        .unwrap()
        .get_document("work")
        .unwrap()
        .contains_key("step"));

    fixture.store = enabled;
    let checking = fixture.issue(1);
    let request = fixture.peer.next().await;
    assert_eq!(request.method, axum::http::Method::GET);
    assert_eq!(request.uri.path(), "/api/v1/api-keys");
    request.json(json!([]));
    assert!(matches!(
        checking.await.unwrap().unwrap(),
        Err(CredentialError::Uncertain)
    ));
    let intent = fixture
        .custody
        .issuance(&fixture.claim)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        intent.identity,
        crate::sandbox::IssuanceIdentity::LegacyUnobserved
    );
    assert_eq!(fixture.peer.count_route("POST", "/api/v1/api-keys"), 0);
    assert_eq!(fixture.peer.count(), 1);
    let floor = fixture
        .client
        .database(&fixture.name)
        .collection::<Document>("sandbox_credentials")
        .find_one(doc! {"_id":"ordinary-work-writer-floor-v1"})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(floor.get_i64("document_schema_version").unwrap(), 3);
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn malformed_or_missing_intent_refuses_another_post() {
    let mut fixture = Fixture::new("mint_missing_custody").await;
    let original = fixture.issue(1);
    let accepted = fixture.prepare().await;
    accepted.stall_body();
    original.abort();
    assert!(original.await.unwrap_err().is_cancelled());
    fixture.takeover().await;
    let rows = fixture
        .client
        .database(&fixture.name)
        .collection::<Document>("sandbox_credential_issuance");
    let retained = rows
        .find_one(doc! {"_id":fixture.claim.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    rows.update_one(
        doc! {"_id":fixture.claim.id.as_str()},
        doc! {"$set":{"record.identity.request_digest":"malformed"}},
    )
    .await
    .unwrap();
    assert!(matches!(
        fixture.issue(1).await.unwrap().unwrap(),
        Err(CredentialError::Security(_))
    ));
    assert_eq!(fixture.peer.count(), 3);
    rows.replace_one(doc! {"_id":fixture.claim.id.as_str()}, retained)
        .await
        .unwrap();
    rows.delete_one(doc! {"_id":fixture.claim.id.as_str()})
        .await
        .unwrap();
    let retry = fixture.issue(1);
    assert!(matches!(
        retry.await.unwrap().unwrap(),
        Err(CredentialError::Unavailable(_))
    ));
    assert_eq!(
        fixture.peer.count(),
        3,
        "missing custody refuses before provider preparation"
    );
    assert_eq!(fixture.peer.count_route("POST", "/api/v1/api-keys"), 1);
    assert!(matches!(
        fixture.custody.issuance(&fixture.claim).await,
        Err(crate::sandbox::CredentialCustodyError::Unavailable(_))
    ));
    fixture.cleanup().await;
}

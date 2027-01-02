use super::*;
use crate::sandbox::credential::CredentialError;
use crate::sandbox::worker::settle_revive_credential;
use layer2_core::sandbox::SandboxLifecycleResult;

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn access_gap_revive_pauses_with_the_same_home_and_conversation_and_can_be_retried() {
    const WHAT: &str = "access-gap-revive";
    let setup = setup_runtime();
    for missing in [false, true] {
        let link = "https://issuer.example.test/oauth-consent?app=client&service=model";
        let revival = on_fixture_thread(&setup, || async {
            let revival = Revival::admit(false).await;
            let mut stale = revival.revive.clone();
            stale.attempt += 1;
            assert!(matches!(
                settle_revive_credential(
                    &revival.store,
                    &stale,
                    Err(CredentialError::WaitingForAccess)
                )
                .await,
                Err(PhaseBError::CustodyLost)
            ));
            let error = if missing {
                CredentialError::MissingConsent {
                    services: vec!["model".into()],
                    consent_url: Some(link.into()),
                }
            } else {
                CredentialError::WaitingForAccess
            };
            let result =
                settle_revive_credential(&revival.store, &revival.revive, Err(error)).await;
            if missing {
                assert!(matches!(result, Err(PhaseBError::Fatal)));
            } else {
                assert!(
                    matches!(result,Err(PhaseBError::RetryAfter(delay)) if delay==Duration::from_secs(1))
                );
            }
            // The deadline can race the refusal. A named service still takes precedence.
            revival.expire_deadline().await;
            revival
        });
        revival.runtime.allow_rollback();
        let adapter = Arc::new(Interposer::new(revival.runtime.adapter.clone(), None));
        let (worker, _) = on_fixture_thread(&setup, || {
            production_worker(&revival.store, &revival.custody, &adapter)
        });
        let workers = Workers::new(TWO_MIB);
        let sites = sweep_until_settled(&setup, &workers, WHAT, &revival, &worker);
        let paused = on_fixture_thread(&setup, || revival.snapshot());
        assert_eq!(paused.sandbox.status, SandboxStatus::Paused);
        assert!(paused.sandbox.runtime.is_none());
        assert_eq!(
            paused.sandbox.lifecycle.home,
            revival.reviving.lifecycle.home
        );
        assert_eq!(
            paused.sandbox.credential.current,
            revival.reviving.credential.current
        );
        assert_eq!(paused.agent.status, AgentStatus::Paused);
        assert_eq!(paused.agent.conversation, revival.agent.conversation);
        assert_eq!(revival.provider(), (0, 0, 0, 0));
        let result =
            SandboxLifecycleResult::observe(&paused.sandbox, None, SystemTime::now(), false)
                .unwrap();
        assert!(!result.continuing);
        if missing {
            assert_eq!(result.code, Some("service_not_allowed"));
            assert_eq!(result.services.unwrap(), ["model"]);
            assert_eq!(result.consent_url.as_deref(), Some(link));
        } else {
            assert_eq!(result.code, Some("sandbox_revive_access_timeout"));
            assert!(result.services.is_none() && result.consent_url.is_none());
        }
        on_fixture_thread(&setup, || async {
            let next = revival
                .store
                .admit_named_revive_fixture(
                    &paused.sandbox,
                    &revival.revive.lease.owner_member,
                    revival.revive.owner_epoch,
                    "another-revive",
                )
                .await;
            assert!(next.lease.op_fence > revival.revive.lease.op_fence);
            revival.runtime.accept_batch_reply();
            let active = revival.runtime.revive(&next).await;
            assert_eq!(active.status, SandboxStatus::Active);
            assert!(active.lifecycle.committed_revive_failure.is_none());
            assert!(active.lifecycle.revive_consent.is_none());
            let agent = revival
                .store
                .get_agent(&revival.agent.id)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(agent.conversation, paused.agent.conversation);
        });
        on_fixture_thread(&setup, move || revival.remove());
        workers.verify(sites);
    }
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn missing_consent_retries_a_failed_write_and_never_overrides_a_lost_claim() {
    use mongodb::bson::doc;
    let setup = setup_runtime();
    on_fixture_thread(&setup, || async {
        let revival = Revival::admit(false).await;
        let before = revival.row().await;
        let db = revival.client.database(&revival.db);
        db.run_command(doc! {
            "collMod": "sandboxes",
            "validator": { "op_key_access.state": { "$ne": "missing" } }
        })
        .await
        .unwrap();
        let missing = || {
            Err(CredentialError::MissingConsent {
                services: vec!["model".to_owned()],
                consent_url: None,
            })
        };
        assert!(matches!(
            settle_revive_credential(&revival.store, &revival.revive, missing()).await,
            Err(PhaseBError::RetryAfter(delay)) if delay == Duration::from_secs(1)
        ));
        let row = revival.row().await;
        assert_eq!(row.get("op_key_access"), before.get("op_key_access"));
        db.run_command(doc! {"collMod": "sandboxes", "validator": {}})
            .await
            .unwrap();
        let mut stale = revival.revive.clone();
        stale.attempt += 1;
        assert!(matches!(
            settle_revive_credential(&revival.store, &stale, missing()).await,
            Err(PhaseBError::CustodyLost)
        ));
        assert!(matches!(
            settle_revive_credential(&revival.store, &revival.revive, missing()).await,
            Err(PhaseBError::Fatal)
        ));
        let row = revival.row().await;
        let receipt = row.get_document("op_key_access").unwrap();
        assert_eq!(receipt.get_str("state").unwrap(), "missing");
        assert_eq!(
            receipt.get_str("op_id").unwrap(),
            revival.revive.lease.op_id
        );
        assert_eq!(revival.provider(), (0, 0, 0, 0));
        revival.remove().await;
    });
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn a_positive_probe_cannot_park_create_when_the_offer_write_fails() {
    use crate::sandbox::credential::SandboxCredentialCustody;
    use crate::sandbox::worker_tests::execution_tests::k1_cold::ColdFixture;
    use mongodb::bson::doc;
    let (f, auth) = ColdFixture::open_signed(None, 3600).await;
    let parent = f.read().await;
    let db = f.mongo.client.database(&f.mongo.rows.namespace().db);
    db.run_command(doc! {
        "collMod": "sandboxes",
        "validator": { "op_key_access.state": { "$ne": "offered" } }
    })
    .await
    .unwrap();
    f.credentials
        .refuse_read(Some(axum::http::StatusCode::UNAUTHORIZED));
    let issue = || {
        f.credentials.controller.issue_for_create(
            &f.custody,
            &parent,
            &f.context,
            SystemTime::now(),
        )
    };
    assert!(matches!(
        issue().await,
        Err(CredentialError::Unavailable(_))
    ));
    assert_eq!(f.credentials.probes(), 1);
    assert_eq!(f.credentials.read_counts(), (1, 0));
    assert!(!f.custody.key_offer_confirmed(&f.context).await.unwrap());
    assert!(f.custody.issuance(&parent).await.unwrap().is_none());
    assert!(f.credentials.mint_requests().is_empty());

    db.run_command(doc! {"collMod": "sandboxes", "validator": {}})
        .await
        .unwrap();
    assert!(matches!(
        issue().await,
        Err(CredentialError::WaitingForAccess)
    ));
    assert_eq!(f.credentials.probes(), 2);
    assert_eq!(f.credentials.read_counts(), (2, 1));
    assert!(f.custody.key_offer_confirmed(&f.context).await.unwrap());
    assert!(f.credentials.mint_requests().is_empty());
    // A saved answer suppresses a second probe. A later definite refusal
    // must still win over that receipt.
    assert!(matches!(
        issue().await,
        Err(CredentialError::WaitingForAccess)
    ));
    assert_eq!(f.credentials.probes(), 2);
    f.credentials
        .probe_reply(axum::http::StatusCode::FORBIDDEN, "exchange_not_allowed");
    assert_eq!(
        auth.probe_key_access().await,
        cma_auth::access_gap::BindingOffer::Off
    );
    assert!(auth.key_access_off());
    assert!(matches!(issue().await, Err(CredentialError::Security(_))));
    assert_eq!(f.credentials.probes(), 3);
    assert_eq!(f.credentials.read_counts(), (2, 1));
    assert!(f.custody.issuance(&parent).await.unwrap().is_none());
    assert!(f.credentials.mint_requests().is_empty());
    f.mongo.drop_database().await;
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn waiting_survives_a_late_offer_but_never_another_active_operation() {
    use mongodb::bson::doc;
    let setup = setup_runtime();
    on_fixture_thread(&setup, || async {
        let revival = Revival::admit(false).await;
        let ctx = &revival.revive;
        assert!(revival.store.note_key_access(ctx, None).await.unwrap());
        assert!(!revival.custody.remember_key_offer(ctx).await.unwrap());
        assert!(revival.custody.key_offer_confirmed(ctx).await.unwrap());
        let rows = revival.sandboxes();
        let id = revival.reviving.id.as_str();
        let row = rows.find_one(doc! {"_id": id}).await.unwrap().unwrap();
        let receipt = row.get_document("op_key_access").unwrap();
        assert_eq!(receipt.get_str("state").unwrap(), "waiting");
        let origin = receipt.get_str("origin").unwrap();
        rows.update_one(
            doc! {"_id":id},
            doc! {"$set":{"op_key_access.origin":"other"}},
        )
        .await
        .unwrap();
        assert!(!revival.custody.key_offer_confirmed(ctx).await.unwrap());
        rows.update_one(
            doc! {"_id":id},
            doc! {"$set":{"op_key_access.origin":origin, "op_key_access.op_id":"other"}},
        )
        .await
        .unwrap();
        assert!(!revival.custody.key_offer_confirmed(ctx).await.unwrap());
        rows.update_one(
            doc! {"_id":id},
            doc! {"$set":{"op_key_access.op_id":&ctx.lease.op_id}},
        )
        .await
        .unwrap();
        assert!(revival.custody.key_offer_confirmed(ctx).await.unwrap());
        revival.expire_deadline().await;
        assert!(!revival.store.note_key_access(ctx, None).await.unwrap());
        rows.update_one(doc! {"_id":id}, doc! {"$set":{"op_lease.op_id":"next"}})
            .await
            .unwrap();
        assert!(!revival.custody.key_offer_confirmed(ctx).await.unwrap());
        revival.remove().await;
    });
}

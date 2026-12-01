use super::*;
use cma_am_auth::{LoginAttempt, RecoveryIntent, SecretDigest, SecretValue};
use layer2_core::StoreError;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set with test commands"]
async fn retirement_reauthorization_wake_survives_ambiguous_sign_in_commit() {
    use mongodb::options::ClientOptions;

    let (reader, name) = database("retirement_unknown_commit").await;
    let store = MongoSandboxStore::open(&reader, &name).await.unwrap();
    let first = retiring_row(&store, "sbx_signin_unknown", "owner", None, true).await;
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    options.app_name = Some(name.clone());
    let writer = Client::with_options(options).unwrap();
    let (auth, owner) = retirement_owner(&writer, &name).await;
    let mut next = owner.clone();
    next.revision += 1;
    next.token_generation += 1;

    let admin = reader.database("admin");
    admin
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": { "times": 5_i32 },
            "data": {
                "failCommands": ["commitTransaction"],
                "appName": &name,
                "writeConcernError": {
                    "code": 50_i32, "codeName": "MaxTimeMSExpired",
                    "errmsg": "synthetic missing commit acknowledgement",
                },
            },
        })
        .await
        .unwrap();
    let outcome = auth
        .store_sign_in_with_retirement_wake(
            SignInSubject::Current {
                incarnation: &owner.incarnation,
                revision: owner.revision,
            },
            next.clone(),
        )
        .await;
    admin
        .run_command(doc! { "configureFailPoint": "failCommand", "mode": "off" })
        .await
        .unwrap();
    assert!(matches!(outcome, Err(StoreError::Unavailable(_))));
    crate::store::test_visibility::majority_barrier(&reader, &name).await;
    assert_eq!(
        auth.subject(&owner.subject)
            .await
            .unwrap()
            .unwrap()
            .revision,
        next.revision
    );
    drop(auth);
    let now = SystemTime::now();
    assert_eq!(store.run_retirement_wake(now).await.unwrap(), 1);
    assert_eq!(
        store
            .get_sandbox(&first.id)
            .await
            .unwrap()
            .unwrap()
            .work
            .ready_at,
        layer2_core::rfc3339_at(now),
    );
    reader.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retirement_reauthorization_wake_survives_consent_callback_loss_and_coalesces() {
    let (client, name) = database("retirement_consent_wake").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (auth, owner) = retirement_owner(&client, &name).await;
    let first = retiring_row(&store, "sbx_consent_first", "owner", None, true).await;
    let later = retiring_row(&store, "sbx_consent_later", "owner", None, true).await;
    let unrelated = SecretDigest::identify("browser", "unrelated");
    let binding = SecretDigest::identify("browser", "initiator");
    let id = SecretDigest::identify("consent-attempt", "attempt");
    let required = [layer2_core::ServiceId::new("example")]
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>();
    auth.put_login_attempt(LoginAttempt {
        id: id.clone(),
        browser_binding: binding.clone(),
        verifier: SecretValue::new("synthetic verifier".into()),
        return_to: None,
        actor_link_intent: None,
        service_authorization: Some(RecoveryIntent {
            subject: owner.subject.clone(),
            issuer: "https://identity.example.test/".into(),
            required: required.clone(),
            requested: required,
            redirect_uri: "https://application.example.test/auth/service-authorization/callback"
                .into(),
            return_to: "/".into(),
        }),
        silent: false,
        consent_requested: true,
        custody_reserved: false,
        started_at: None,
        expires_at: SystemTime::now() + Duration::from_secs(120),
    })
    .await
    .unwrap();
    assert!(auth
        .take_service_authorization_with_retirement_wake(&id, &unrelated)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        store.run_retirement_wake(SystemTime::now()).await.unwrap(),
        0
    );
    assert!(auth
        .take_service_authorization_with_retirement_wake(&id, &binding)
        .await
        .unwrap()
        .is_none());
    auth.put_browser_login(cma_am_auth::BrowserLogin {
        id: binding.clone(),
        subject: owner.subject.clone(),
        expires_at: SystemTime::now() + Duration::from_secs(120),
    })
    .await
    .unwrap();
    assert!(auth
        .take_service_authorization_with_retirement_wake(&id, &binding)
        .await
        .unwrap()
        .is_some());
    assert!(auth
        .take_service_authorization_with_retirement_wake(&id, &binding)
        .await
        .unwrap()
        .is_none());
    // The provider effect can outlive the request. Drain without invoking the
    // callback's post-redemption notification.
    drop(auth);
    drop(store);
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let now = SystemTime::now();
    assert_eq!(store.run_retirement_wake_page(now, 1).await.unwrap(), 1);
    let phase = store
        .sandbox_admissions
        .find_one(doc! { "_id": crate::store::retirement_wake::owner_intent_id(&owner.subject) })
        .await
        .unwrap()
        .unwrap();
    let active = phase.get_document("retirement_wake").unwrap();
    assert_eq!(active.get_str("after").unwrap(), first.id.as_str());
    for _ in 0..3 {
        store.wake_retirement(&owner.subject).await.unwrap();
    }
    let updated = store
        .sandbox_admissions
        .find_one(doc! { "_id": crate::store::retirement_wake::owner_intent_id(&owner.subject) })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(updated.get_document("retirement_wake").unwrap(), active);
    assert!(updated.get_datetime("retirement_wake_next_at").is_ok());
    assert_eq!(
        store
            .run_retirement_wake_page(SystemTime::now(), 16)
            .await
            .unwrap(),
        1
    );
    assert!(
        store
            .get_sandbox(&later.id)
            .await
            .unwrap()
            .unwrap()
            .work
            .retirement_credential_recovery
            .unwrap()
            .authorization_updated
    );
    let promoted = store
        .sandbox_admissions
        .find_one(doc! { "_id": crate::store::retirement_wake::owner_intent_id(&owner.subject) })
        .await
        .unwrap()
        .unwrap();
    assert!(promoted
        .get_document("retirement_wake")
        .unwrap()
        .get("after")
        .is_none());
    assert!(promoted.get("retirement_wake_next_at").is_none());
    store.run_retirement_wake(SystemTime::now()).await.unwrap();
    let complete = store
        .sandbox_admissions
        .find_one(doc! { "_id": crate::store::retirement_wake::owner_intent_id(&owner.subject) })
        .await
        .unwrap()
        .unwrap();
    assert!(complete.get("retirement_wake").is_none());
    client.database(&name).drop().await.unwrap();
}

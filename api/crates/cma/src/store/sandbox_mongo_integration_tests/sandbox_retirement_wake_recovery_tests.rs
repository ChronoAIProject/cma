use super::*;
use cma_am_auth::{LoginAttempt, RecoveryIntent, SecretDigest, SecretValue};
use layer2_core::StoreError;
use mongodb::bson::Document;

fn historical_wake_id(owner: &SubjectId) -> Document {
    doc! { "retirement_wake_owner": owner.as_str() }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set with test commands"]
async fn retirement_owner_sign_in_survives_ambiguous_write_without_enqueuing_legacy_work() {
    use mongodb::options::ClientOptions;

    let (reader, name) = database("retirement_unknown_sign_in_write").await;
    let store = MongoSandboxStore::open(&reader, &name).await.unwrap();
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    options.app_name = Some(name.clone());
    options.retry_writes = Some(false);
    let writer = Client::with_options(options).unwrap();
    let (auth, owner) = retirement_owner(&writer, &name).await;
    let mut next = owner.clone();
    next.revision += 1;
    next.token_generation += 1;

    let admin = reader.database("admin");
    admin
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": { "times": 1_i32 },
            "data": {
                "failCommands": ["update"],
                "appName": &name,
                "writeConcernError": {
                    "code": 50_i32, "codeName": "MaxTimeMSExpired",
                    "errmsg": "synthetic missing write acknowledgement",
                },
            },
        })
        .await
        .unwrap();
    let outcome = auth
        .replace_subject(&owner.incarnation, owner.revision, next.clone())
        .await;
    admin
        .run_command(doc! { "configureFailPoint": "failCommand", "mode": "off" })
        .await
        .unwrap();
    assert!(matches!(outcome, Err(StoreError::Unavailable(_))));
    crate::store::test_visibility::majority_barrier(&reader, &name).await;
    let replacement = reopen_auth(&reader, &name).await;
    let persisted = replacement.subject(&owner.subject).await.unwrap().unwrap();
    assert_eq!(persisted.revision, next.revision);
    assert_eq!(persisted.token_generation, next.token_generation);
    assert!(!replacement
        .replace_subject(&owner.incarnation, owner.revision, next)
        .await
        .unwrap());
    assert!(store
        .sandbox_admissions
        .find_one(doc! { "_id": historical_wake_id(&owner.subject) })
        .await
        .unwrap()
        .is_none());
    reader.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retirement_owner_consent_is_consumed_once_without_restarting_a_legacy_wake() {
    let (client, name) = database("retirement_consent_custody").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (auth, owner) = retirement_owner(&client, &name).await;
    let legacy_filter = doc! { "_id": historical_wake_id(&owner.subject) };
    let mut historical = legacy_filter.clone();
    historical.insert(
        "retirement_wake",
        doc! { "generation": "historical", "after": "sbx_retirement_first" },
    );
    historical.insert("retirement_wake_next_at", mongodb::bson::DateTime::now());
    store
        .sandbox_admissions
        .insert_one(historical.clone())
        .await
        .unwrap();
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
        .take_login_attempt(&id, &unrelated)
        .await
        .unwrap()
        .is_none());
    assert!(auth
        .take_login_attempt(&id, &binding)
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
    let redeemed = auth
        .take_login_attempt(&id, &binding)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        redeemed.service_authorization.unwrap().subject,
        owner.subject
    );
    drop(auth);
    let replacement = reopen_auth(&client, &name).await;
    assert!(replacement
        .take_login_attempt(&id, &binding)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        store
            .sandbox_admissions
            .find_one(legacy_filter)
            .await
            .unwrap(),
        Some(historical)
    );
    client.database(&name).drop().await.unwrap();
}

async fn reopen_auth(client: &Client, database: &str) -> crate::store::MongoAuthStore {
    let key = crate::store::encryption::AuthEncryptionKey::from_base64(
        "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
    )
    .unwrap();
    crate::store::MongoAuthStore::open(client, database, "retirement-wake-test", &key)
        .await
        .unwrap()
}

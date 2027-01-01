use std::time::SystemTime;

use layer2_core::Capability;
use mongodb::bson::{spec::BinarySubtype, Binary};

use super::*;

const ACCESS_SECRET: &str = "access-secret";
const REFRESH_SECRET: &str = "refresh-secret";

pub(super) async fn store() -> MongoAuthStore {
    let client = Client::with_uri_str("mongodb://127.0.0.1:27017")
        .await
        .unwrap();
    let key =
        AuthEncryptionKey::from_base64("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=").unwrap();
    MongoAuthStore {
        client: client.clone(),
        sign_in_wake: Default::default(),
        browser_logins: client.database("test").collection(BROWSER_LOGINS),
        login_attempts: client.database("test").collection(LOGIN_ATTEMPTS),
        subjects: client.database("test").collection(SUBJECTS),
        api_bearers: client.database("test").collection(API_BEARERS),
        actor_links: client.database("test").collection(ACTOR_LINKS),
        proxy_grants: client.database("test").collection(PROXY_GRANTS),
        cipher: AuthCipher::new("test", &key).unwrap(),
    }
}

fn subject_state(tokens: Option<DurableSubjectTokens>) -> SubjectAuthState {
    SubjectAuthState::new(
        SubjectId::new("subject-a"),
        Authorization::new([Capability::UseOwnSandboxes, Capability::ReadActivityLog]),
        Profile {
            display_name: Some("Example Person".into()),
            email: Some("person@example.test".into()),
            avatar_url: Some("https://example.test/avatar.png".into()),
        },
        tokens,
    )
}

fn subject_tokens() -> DurableSubjectTokens {
    DurableSubjectTokens {
        access_token: SecretValue::new(ACCESS_SECRET.into()),
        refresh_token: Some(SecretValue::new(REFRESH_SECRET.into())),
        expires_at: SystemTime::UNIX_EPOCH + Duration::from_secs(10),
    }
}

#[tokio::test]
async fn login_verifier_is_encrypted_and_bound_to_its_attempt() {
    let store = store().await;
    let original = LoginAttempt {
        id: SecretDigest::identify("attempt", "state-a"),
        browser_binding: SecretDigest::identify("browser", "binding-a"),
        verifier: SecretValue::new("pkce-verifier-secret".into()),
        return_to: Some("/t/pub_test".into()),
        actor_link_intent: Some(crate::auth::actor_links::ActorLoginIntent {
            link_id: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
            actor_key: "attested-actor-key".into(),
            revision: 3,
        }),
        service_authorization: None,
        silent: true,
        consent_requested: true,
        custody_reserved: false,
        started_at: None,
        expires_at: SystemTime::UNIX_EPOCH + Duration::from_secs(20),
    };

    let document = store.login_to_doc(original.clone()).unwrap();
    assert_eq!(document.document_schema_version, DOCUMENT_SCHEMA_VERSION);
    assert!(!format!("{document:?}").contains(original.verifier.expose()));

    let restored = store.login_from_doc(document).unwrap();
    assert_eq!(restored.id, original.id);
    assert_eq!(restored.browser_binding, original.browser_binding);
    assert_eq!(restored.verifier, original.verifier);
    assert_eq!(restored.return_to, original.return_to);
    assert_eq!(restored.actor_link_intent, original.actor_link_intent);
    assert_eq!(restored.silent, original.silent);
    assert_eq!(restored.consent_requested, original.consent_requested);
    assert_eq!(restored.expires_at, original.expires_at);

    let mut moved = store.login_to_doc(original).unwrap();
    moved.id = binary(*SecretDigest::identify("attempt", "state-b").as_bytes());
    assert!(matches!(
        store.login_from_doc(moved),
        Err(StoreError::Malformed(_))
    ));
}

#[tokio::test]
async fn service_authorization_custody_keeps_the_bound_intent_encrypted() {
    use crate::auth::service_authorization::RecoveryIntent;
    use layer2_core::ServiceId;

    let store = store().await;
    let service = ServiceId::new("synthetic-service");
    let intent = RecoveryIntent {
        subject: SubjectId::new("synthetic-subject"),
        issuer: "https://issuing.example/".into(),
        required: [service.clone()].into(),
        requested: [service].into(),
        redirect_uri: "https://app.example/auth/service-authorization/callback".into(),
        return_to: "/agents/draft".into(),
    };
    let attempt = LoginAttempt {
        id: SecretDigest::identify("attempt", "consent"),
        browser_binding: SecretDigest::identify("browser", "original"),
        verifier: SecretValue::new("synthetic-verifier".into()),
        return_to: None,
        actor_link_intent: None,
        service_authorization: Some(intent.clone()),
        silent: false,
        consent_requested: false,
        custody_reserved: false,
        started_at: None,
        expires_at: SystemTime::UNIX_EPOCH + Duration::from_secs(20),
    };
    let document = store.login_to_doc(attempt).unwrap();
    let view = format!("{document:?}");
    assert!(!view.contains(intent.subject.as_str()));
    assert!(!view.contains(&intent.return_to));
    assert_eq!(
        store
            .login_from_doc(document)
            .unwrap()
            .service_authorization,
        Some(intent)
    );
}

#[tokio::test]
async fn subject_secrets_and_metadata_round_trip() {
    let store = store().await;
    let original = subject_state(Some(subject_tokens()));
    let document = store.subject_to_doc(original.clone()).unwrap();
    assert_eq!(document.document_schema_version, DOCUMENT_SCHEMA_VERSION);
    let diagnostic = format!("{document:?}");
    assert!(!diagnostic.contains(ACCESS_SECRET));
    assert!(!diagnostic.contains(REFRESH_SECRET));

    let restored = store.subject_from_doc(document).unwrap();
    assert_eq!(restored.subject, original.subject);
    assert_eq!(restored.incarnation, original.incarnation);
    assert_eq!(restored.revision, original.revision);
    assert_eq!(restored.token_generation, original.token_generation);
    assert_eq!(restored.refresh_lease, original.refresh_lease);
    assert_eq!(restored.authorization, original.authorization);
    assert_eq!(restored.profile, original.profile);
    let restored_tokens = restored.tokens.unwrap();
    let original_tokens = original.tokens.unwrap();
    assert_eq!(restored_tokens.access_token, original_tokens.access_token);
    assert_eq!(restored_tokens.refresh_token, original_tokens.refresh_token);
    assert_eq!(restored_tokens.expires_at, original_tokens.expires_at);
}

// The reader before binding support retained exactly these fields.
#[derive(Serialize, Deserialize)]
struct PreviousSubjectDoc {
    #[serde(rename = "_id")]
    subject: String,
    document_schema_version: i64,
    incarnation: String,
    revision: u64,
    token_generation: u64,
    #[serde(deserialize_with = "required_refresh_lease")]
    refresh_lease: Option<RefreshLeaseDoc>,
    authorization: Authorization,
    profile: Profile,
    access_token: Option<CipherEnvelope>,
    refresh_token: Option<CipherEnvelope>,
    token_expires_at: Option<DateTime>,
}

#[tokio::test]
async fn subjects_without_handles_keep_the_exact_previous_bson_shape() {
    use mongodb::bson::{deserialize_from_slice, serialize_to_vec};

    let store = store().await;
    for tokens in [None, Some(subject_tokens())] {
        let original = subject_state(tokens);
        let doc = store.subject_to_doc(original.clone()).unwrap();
        // Compare identical sealed fields. Sealing again generates new nonces.
        let current = serialize_to_vec(&doc).unwrap();
        let previous: PreviousSubjectDoc = deserialize_from_slice(&current).unwrap();
        let old = serialize_to_vec(&previous).unwrap();
        assert_eq!(current, old);
        let decoded: SubjectDoc = deserialize_from_slice(&old).unwrap();
        assert_eq!(serialize_to_vec(&decoded).unwrap(), old);
        let restored = store.subject_from_doc(decoded).unwrap();
        assert!(restored.access_handle.is_none());
        assert_eq!(restored.tokens, original.tokens);
    }
}

#[tokio::test]
async fn subject_handle_requires_both_fields_bound_to_the_subject_and_field() {
    use mongodb::bson::{deserialize_from_slice, serialize_to_vec};
    let store = store().await;
    let mut tokens = subject_tokens();
    tokens.refresh_token = None;
    let mut original = subject_state(Some(tokens));
    original.access_handle = Some(cma_auth::AccessHandle {
        binding_id: SecretValue::new("fixture-binding-id".into()),
        signing_key: SecretValue::new("fixture-signing-material".into()),
        limited: true,
    });
    let document = store.subject_to_doc(original.clone()).unwrap();
    let bytes = serialize_to_vec(&document).unwrap();
    let diagnostic = format!("{original:?} {document:?}");
    for secret in ["fixture-binding-id", "fixture-signing-material"] {
        assert!(!bytes
            .windows(secret.len())
            .any(|window| window == secret.as_bytes()));
        assert!(!diagnostic.contains(secret));
    }
    let restored = store
        .subject_from_doc(deserialize_from_slice(&bytes).unwrap())
        .unwrap();
    assert_eq!(restored.access_handle, original.access_handle);
    assert_eq!(restored.tokens, original.tokens);

    let stored: Document = deserialize_from_slice(&bytes).unwrap();
    assert!(stored.get_bool("access_limited").unwrap());
    for field in ["access_binding_id", "access_signing_key", "access_limited"] {
        let mut malformed = stored.clone();
        malformed.insert(field, "fixture-unsealed-material");
        let error = store.subject_from_document(malformed).unwrap_err();
        assert!(matches!(error, StoreError::Malformed(_)));
        assert!(!format!("{error:?} {error}").contains("fixture-unsealed-material"));
    }
    let mut full = original.clone();
    full.access_handle.as_mut().unwrap().limited = false;
    let full_doc = store.subject_to_doc(full.clone()).unwrap();
    let full_bytes = serialize_to_vec(&full_doc).unwrap();
    let stored: Document = deserialize_from_slice(&full_bytes).unwrap();
    assert!(!stored.contains_key("access_limited"));
    let decoded = store
        .subject_from_doc(deserialize_from_slice(&full_bytes).unwrap())
        .unwrap();
    assert_eq!(decoded.access_handle, full.access_handle);
    let mut orphan = store.subject_to_doc(subject_state(None)).unwrap();
    orphan.access_limited = true;
    let mut missing_key = document.clone();
    missing_key.access_signing_key = None;
    let mut missing_id = document.clone();
    missing_id.access_binding_id = None;
    let mut swapped = document.clone();
    std::mem::swap(
        &mut swapped.access_binding_id,
        &mut swapped.access_signing_key,
    );
    let mut foreign = subject_state(original.tokens.clone());
    foreign.subject = SubjectId::new("other-owner");
    let mut foreign = store.subject_to_doc(foreign).unwrap();
    foreign.access_binding_id = document.access_binding_id;
    foreign.access_signing_key = document.access_signing_key;
    for broken in [missing_key, missing_id, swapped, foreign, orphan] {
        assert!(matches!(
            store.subject_from_doc(broken),
            Err(StoreError::Malformed(_))
        ));
    }

    let old: PreviousSubjectDoc = deserialize_from_slice(&bytes).unwrap();
    let rewritten = serialize_to_vec(&old).unwrap();
    let used_up = store
        .subject_from_doc(deserialize_from_slice(&rewritten).unwrap())
        .unwrap();
    assert_eq!(used_up.tokens, original.tokens);
    assert!(used_up.access_handle.is_none());
    assert_eq!(used_up.renewal(), cma_auth::person_access::Renewal::Absent);
}

#[test]
fn browser_login_documents_are_explicitly_schema_v1() {
    let document = MongoAuthStore::browser_login_to_doc(BrowserLogin {
        id: SecretDigest::identify("browser", "login"),
        subject: SubjectId::new("subject-a"),
        expires_at: SystemTime::UNIX_EPOCH + Duration::from_secs(20),
    });
    assert_eq!(document.document_schema_version, DOCUMENT_SCHEMA_VERSION);
}

#[tokio::test]
async fn tokenless_subject_round_trips_without_inventing_tokens() {
    let store = store().await;
    let original = subject_state(None);
    let restored = store
        .subject_from_doc(store.subject_to_doc(original.clone()).unwrap())
        .unwrap();

    assert_eq!(restored.subject, original.subject);
    assert_eq!(restored.authorization, original.authorization);
    assert_eq!(restored.profile, original.profile);
    assert!(restored.tokens.is_none());
}

#[tokio::test]
async fn partial_subject_token_shapes_fail_closed() {
    let store = store().await;

    let mut missing_expiry = store
        .subject_to_doc(subject_state(Some(subject_tokens())))
        .unwrap();
    missing_expiry.token_expires_at = None;
    assert!(matches!(
        store.subject_from_doc(missing_expiry),
        Err(StoreError::Malformed(_))
    ));

    let mut missing_access = store
        .subject_to_doc(subject_state(Some(subject_tokens())))
        .unwrap();
    missing_access.access_token = None;
    assert!(matches!(
        store.subject_from_doc(missing_access),
        Err(StoreError::Malformed(_))
    ));

    let mut encrypted = store
        .subject_to_doc(subject_state(Some(subject_tokens())))
        .unwrap();
    let refresh_token = encrypted.refresh_token.take();
    let mut refresh_only = store.subject_to_doc(subject_state(None)).unwrap();
    refresh_only.refresh_token = refresh_token;
    assert!(matches!(
        store.subject_from_doc(refresh_only),
        Err(StoreError::Malformed(_))
    ));
}

#[tokio::test]
async fn moving_subject_ciphertext_between_fields_fails_integrity_validation() {
    let store = store().await;
    let mut document = store
        .subject_to_doc(subject_state(Some(subject_tokens())))
        .unwrap();
    std::mem::swap(&mut document.access_token, &mut document.refresh_token);

    assert!(matches!(
        store.subject_from_doc(document),
        Err(StoreError::Malformed(_))
    ));
}

#[test]
fn stored_digests_require_generic_binary_with_exactly_32_bytes() {
    let value = SecretDigest::identify("browser", "value");
    assert_eq!(
        digest(&binary(*value.as_bytes()), "browser").unwrap(),
        value
    );

    let unsupported = Binary {
        subtype: BinarySubtype::Uuid,
        bytes: vec![0; 32],
    };
    assert!(matches!(
        digest(&unsupported, "browser"),
        Err(StoreError::Malformed(_))
    ));

    let wrong_length = Binary {
        subtype: BinarySubtype::Generic,
        bytes: vec![0; 31],
    };
    assert!(matches!(
        digest(&wrong_length, "browser"),
        Err(StoreError::Malformed(_))
    ));
}

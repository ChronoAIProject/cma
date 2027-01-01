use super::super::test_fixture::{DeferredFixture, INITIAL};
use super::*;
use crate::auth::persistence::{AuthStore, MemoryAuthStore, SecretValue};
use crate::{
    actor_links::{ActorActivation, ActorBrowserConsent, ActorLinkRecord},
    AccessHandle,
};
use layer2_core::sandbox::{agent_io::ApprovalOrigin, SandboxCredentialPrerequisite};
use std::sync::Arc;

#[tokio::test]
async fn handle_only_renewal_keeps_personal_and_delegated_custody_checks() {
    let fixture = DeferredFixture::new().await;
    fixture
        .set_introspection(axum::http::StatusCode::OK, &["cma:*"])
        .await;
    let mut state = fixture.seed().await;
    state.tokens.as_mut().unwrap().refresh_token = None;
    state.access_handle = Some(AccessHandle {
        binding_id: SecretValue::new("fixture-binding".into()),
        signing_key: crate::auth::person_access::proof::generate_key().unwrap(),
        limited: false,
    });
    fixture.store.put_subject(state.clone()).await.unwrap();
    let mut request = RequestAuth {
        binding: None,
        credential_source: CredentialSource::Retained,
        subject: state.subject.clone(),
        authorization: state.authorization.clone(),
        profile: state.profile.clone(),
        delegated_credential: Some(INITIAL.into()),
        asserted_person: false,
        approval_origin: ApprovalOrigin::Person,
    };
    assert!(fixture.auth.authorize_bot_request(&request).await.unwrap());
    request.delegated_credential = Some("different".into());
    assert!(!fixture.auth.authorize_bot_request(&request).await.unwrap());
    assert_eq!(
        fixture
            .auth
            .bot_owner_token(&state.subject)
            .await
            .unwrap()
            .expose(),
        INITIAL
    );
    assert!(fixture
        .auth
        .bot_owner_token_fenced(&state.subject, Some("other"))
        .await
        .is_err());
    assert_eq!(fixture.auth.check(&state.subject).await, Ok(()));

    let store = Arc::new(MemoryAuthStore::default());
    let auth = AuthState::with_store(
        crate::http_projection_fixture::PROJECTION,
        AuthMode::Provider {
            base_url: "https://issuer.example.test".into(),
            client_id: "fixture-client".into(),
            client_secret: "fixture-secret".into(),
            public_url: "https://cma.example.test".into(),
        },
        None,
        store.clone(),
    );
    store.put_subject(state.clone()).await.unwrap();
    let actor = EventActor {
        binding_id: "binding".into(),
        channel_id: "channel".into(),
        conversation_id: "conversation".into(),
        actor_id: "actor".into(),
        platform: "fixture".into(),
    };
    let link = ActorLinkRecord {
        actor_key: actor.key().unwrap(),
        actor,
        link_id: uuid::Uuid::new_v4().simple().to_string(),
        revision: 1,
        expires_at: 0,
        subject: Some(state.subject.clone()),
        incarnation: Some(state.incarnation.clone()),
        profile: Default::default(),
        confirmation_digest: None,
        confirmation_failures: 0,
        active: true,
        revoked: false,
        renewed_at: 0,
        activation: ActorActivation::BrowserConsent,
        browser_consent: Some(ActorBrowserConsent {
            attempt_digest: crate::token::random_token(),
            browser_digest: crate::token::random_token(),
            csrf_token: uuid::Uuid::new_v4().simple().to_string(),
            review_revision: 1,
            approved_at: Some(1),
        }),
        origin: None,
        wakeup: None,
    };
    let id = link.link_id.clone();
    assert!(store.replace_actor_link(None, link).await.unwrap());
    let custody = auth
        .delegated_custody(&state.subject, &id, true)
        .await
        .unwrap();
    auth.require_delegated_custody(&custody).await.unwrap();

    state.access_handle = None;
    state.token_generation += 1;
    state.revision += 1;
    store.put_subject(state.clone()).await.unwrap();
    assert!(matches!(
        auth.delegated_custody(&state.subject, &id, false).await,
        Err(CommandAuthorizationError::Revoked)
    ));
    assert!(auth.require_delegated_custody(&custody).await.is_err());
    assert!(!auth
        .authorize_bot_request(&RequestAuth {
            delegated_credential: Some(INITIAL.into()),
            ..request
        })
        .await
        .unwrap());
    assert!(auth.check(&state.subject).await.is_err());
}

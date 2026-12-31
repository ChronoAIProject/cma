use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use axum::{http::StatusCode, Router};
use base64::Engine as _;
use layer2_core::account_deletion::{AccountDeletionError, AccountStanding};
use layer2_core::resource_access::{CallerContext, CredentialSource, ResourceActor};
use layer2_core::sandbox::agent_environment::computer_recovery::ComputerRecoveryOwnerAuthority;
use layer2_core::sandbox::agent_io::*;
use layer2_core::sandbox::control::*;
use layer2_core::{SandboxId, SubjectId};
use serde_json::{json, Value};

use super::test_fixture::*;
use super::{cookie_authorization, custody::CommandCustody};
use crate::auth::persistence::SecretValue;

#[derive(Default)]
struct RefusingStanding(Mutex<Vec<SubjectId>>);

#[async_trait::async_trait]
impl AccountStanding for RefusingStanding {
    async fn erasing(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError> {
        self.0.lock().unwrap().push(subject.clone());
        Ok(true)
    }
}

#[tokio::test]
async fn retained_actor_custody_checks_standing_before_loading_its_route() {
    let standing = Arc::new(RefusingStanding::default());
    let fixture = DeferredFixture::with_routes(Router::new(), |auth| {
        auth.with_account_standing(standing.clone())
    })
    .await;
    let subject = SubjectId::new("actual-actor");
    let actor = ResourceActor::Human {
        subject: subject.clone(),
    };
    let authority = AgentAuthorizationRevision {
        authority_id: "personal:fixture".into(),
        policy_revision: 1,
        grant_revision: None,
        replay_principal: None,
    };

    assert!(matches!(
        fixture.auth.command_actor_custody(&actor, &authority).await,
        Err(CommandAuthorizationError::Revoked)
    ));
    assert_eq!(*standing.0.lock().unwrap(), [subject]);
    assert!(fixture.observed_store.reads.lock().unwrap().is_empty());
}

#[tokio::test]
async fn same_incarnation_rotation_recovers_command_admission_and_deferred_execution() {
    for old_status in [StatusCode::OK, StatusCode::UNAUTHORIZED] {
        let f = DeferredFixture::new().await;
        let mut state = f.seed().await;
        let authority = f
            .auth
            .personal_command_authority(&caller(), INITIAL)
            .await
            .unwrap();
        let command = envelope(
            authority.clone(),
            AgentOwner::Person {
                subject: caller().subject,
            },
        );
        let original = f.hold_introspection(old_status, &["cma:sandbox:use"]).await;
        let auth = f.auth.clone();
        let cmd = command.clone();
        let pending = tokio::spawn(async move { auth.authorize_command(&cmd).await });
        reached(&original).await;
        advance(&mut state, ROTATED);
        f.store.put_subject(state.clone()).await.unwrap();
        let successor = f
            .hold_introspection(StatusCode::OK, &["cma:sandbox:use"])
            .await;
        original.release.notify_one();
        reached(&successor).await;
        f.set_introspection(StatusCode::OK, &["cma:sandbox:use"])
            .await;
        successor.release.notify_one();
        assert_eq!(
            pending.await.unwrap(),
            Ok(caller()),
            "old_status={old_status}"
        );

        let original = f.hold_introspection(old_status, &["cma:sandbox:use"]).await;
        let auth = f.auth.clone();
        let pending =
            tokio::spawn(async move { auth.personal_command_authority(&caller(), ROTATED).await });
        reached(&original).await;
        advance(&mut state, SECOND_ROTATED);
        f.store.put_subject(state.clone()).await.unwrap();
        f.set_introspection(StatusCode::OK, &["cma:sandbox:use"])
            .await;
        original.release.notify_one();
        assert_eq!(
            pending.await.unwrap(),
            Ok(authority),
            "admission old_status={old_status}"
        );
    }
}

#[tokio::test]
async fn deferred_command_recovers_durable_successor_after_local_publication_change() {
    let f = DeferredFixture::new().await;
    let mut due = f.seed().await;
    due.tokens.as_mut().unwrap().expires_at = SystemTime::now() + Duration::from_secs(30);
    f.store.put_subject(due.clone()).await.unwrap();
    let mut custody = CommandCustody::Personal(due.clone());
    let original = f
        .hold_introspection(StatusCode::OK, &["cma:sandbox:use"])
        .await;
    let auth = f.auth.clone();
    let pending = tokio::spawn(async move {
        let request = auth.verify_command_custody(&mut custody).await?;
        auth.require_command_custody(&custody).await?;
        Ok::<_, CommandAuthorizationError>((request, custody))
    });
    reached(&original).await;

    crate::auth::refresh::refresh_if_needed(&f.auth, &mut due)
        .await
        .unwrap();
    assert_eq!(f.provider.exchange_requests.load(Ordering::SeqCst), 1);
    let successor = f
        .hold_introspection(StatusCode::OK, &["cma:sandbox:use"])
        .await;
    original.release.notify_one();
    reached(&successor).await;
    assert!(!pending.is_finished());
    f.set_introspection(StatusCode::OK, &["cma:sandbox:use"])
        .await;
    successor.release.notify_one();

    let (request, CommandCustody::Personal(custody)) = pending.await.unwrap().unwrap() else {
        panic!("the command must keep personal custody");
    };
    assert_eq!(request.subject, caller().subject);
    assert_eq!(request.authorization, caller().authorization);
    assert_eq!(request.delegated_credential.as_deref(), Some(ROTATED));
    assert_eq!(custody.incarnation, due.incarnation);
    assert_eq!(custody.token_generation, due.token_generation);
    assert_eq!(
        custody.tokens.as_ref().unwrap().access_token.expose(),
        ROTATED
    );
    assert_eq!(f.provider.requests.load(Ordering::SeqCst), 5);
}

#[tokio::test]
async fn deferred_command_publication_change_without_successor_is_unavailable() {
    let f = DeferredFixture::new().await;
    f.seed().await;
    let authority = f
        .auth
        .personal_command_authority(&caller(), INITIAL)
        .await
        .unwrap();
    let command = envelope(
        authority,
        AgentOwner::Person {
            subject: caller().subject,
        },
    );
    let before = f.provider.requests.load(Ordering::SeqCst);
    let original = f
        .hold_introspection(StatusCode::OK, &["cma:sandbox:use"])
        .await;
    let auth = f.auth.clone();
    let pending = tokio::spawn(async move { auth.authorize_command(&command).await });
    reached(&original).await;
    f.auth.identity_store.invalidate_token(INITIAL);
    f.set_introspection(StatusCode::OK, &["cma:sandbox:use"])
        .await;
    original.release.notify_one();

    assert_eq!(
        pending.await.unwrap(),
        Err(CommandAuthorizationError::Unavailable)
    );
    assert_eq!(f.provider.requests.load(Ordering::SeqCst) - before, 2);
}

#[tokio::test]
async fn same_incarnation_rotation_updates_custody_for_resource_owner_control_and_recovery() {
    let f = DeferredFixture::new().await;
    let mut state = f.seed().await;
    let authority = f
        .auth
        .personal_command_authority(&caller(), INITIAL)
        .await
        .unwrap();
    let (store, access, owner) = shared_resources(f.auth.clone()).await;
    let command = envelope(authority.clone(), owner);
    *f.provider.expected_org_token.write().await = ROTATED.into();

    let original = f
        .hold_introspection(StatusCode::UNAUTHORIZED, &["cma:sandbox:use"])
        .await;
    let auth = f.auth.clone();
    let access_clone = access.clone();
    let cmd = command.clone();
    let pending =
        tokio::spawn(async move { auth.authorize_resource_command(&access_clone, &cmd).await });
    reached(&original).await;
    advance(&mut state, ROTATED);
    f.store.put_subject(state.clone()).await.unwrap();
    f.set_introspection(StatusCode::OK, &["cma:sandbox:use"])
        .await;
    original.release.notify_one();
    let proof = pending.await.unwrap().unwrap();
    proof.fence().require_envelope(&command).unwrap();
    assert_eq!(f.provider.org_requests.load(Ordering::SeqCst), 1);

    let original = f
        .hold_introspection(StatusCode::OK, &["cma:sandbox:use"])
        .await;
    let auth = f.auth.clone();
    let rev = authority.clone();
    let pending = tokio::spawn(async move {
        auth.retained_personal_owner_authority(&SubjectId::new("owner"), &rev)
            .await
    });
    reached(&original).await;
    advance(&mut state, SECOND_ROTATED);
    f.store.put_subject(state.clone()).await.unwrap();
    f.set_introspection(StatusCode::OK, &["cma:sandbox:use"])
        .await;
    original.release.notify_one();
    let (_ctx, secret) = pending.await.unwrap().unwrap();
    assert_eq!(secret.expose(), SECOND_ROTATED);

    *f.provider.expected_org_token.write().await = SECOND_ROTATED.into();
    let ctrl_context = CallerContext {
        credential_source: CredentialSource::Retained,
        caller: caller(),
        actor: ResourceActor::Human {
            subject: caller().subject,
        },
        credential: f
            .auth
            .provider_credential_context(&caller().subject, SECOND_ROTATED)
            .unwrap(),
        memberships: vec![],
    };
    let control = SandboxControlService::new(store, Arc::new(access.clone()), f.auth.clone())
        .admit(
            &ctrl_context,
            SECOND_ROTATED,
            SandboxControlSubmission {
                sandbox_id: SandboxId("sandbox".into()),
                command: SandboxControl::Pause,
                expected_revision: 1,
                idempotency_key: "ctrl-key".into(),
            },
        )
        .await
        .unwrap();
    *f.provider.expected_org_token.write().await = "fixture-third-token".into();
    let original = f
        .hold_introspection(StatusCode::OK, &["cma:sandbox:use"])
        .await;
    let auth = f.auth.clone();
    let access_clone = access.clone();
    let ctrl = control.clone();
    let pending =
        tokio::spawn(async move { auth.authorize_sandbox_control(&access_clone, &ctrl).await });
    reached(&original).await;
    advance(&mut state, "fixture-third-token");
    f.store.put_subject(state.clone()).await.unwrap();
    f.set_introspection(StatusCode::OK, &["cma:sandbox:use"])
        .await;
    original.release.notify_one();
    pending.await.unwrap().unwrap().require_current().unwrap();

    let original = f
        .hold_introspection(StatusCode::OK, &["cma:sandbox:use"])
        .await;
    let auth = f.auth.clone();
    let pending =
        tokio::spawn(async move { auth.current_permission(&SubjectId::new("owner")).await });
    reached(&original).await;
    advance(&mut state, "fixture-fourth-token");
    f.store.put_subject(state.clone()).await.unwrap();
    f.set_introspection(StatusCode::OK, &["cma:sandbox:use"])
        .await;
    original.release.notify_one();
    let perm = pending.await.unwrap().unwrap();
    assert_eq!(
        perm.revision,
        format!("{}:{}", authority.authority_id, state.token_generation)
    );
}

#[tokio::test]
async fn expired_snapshot_recovers_only_when_same_incarnation_successor_exists() {
    let f = DeferredFixture::new().await;
    let mut state = f.seed().await;
    let mut expired = state.clone();
    expired.tokens.as_mut().unwrap().expires_at = SystemTime::UNIX_EPOCH;
    advance(&mut state, ROTATED);
    f.store.put_subject(state.clone()).await.unwrap();

    let request = f.auth.verify_human_state(&mut expired).await.unwrap();
    assert_eq!(request.delegated_credential.as_deref(), Some(ROTATED));
    assert_eq!(expired.token_generation, state.token_generation);

    let mut unrotated = state.clone();
    unrotated.tokens.as_mut().unwrap().expires_at = SystemTime::UNIX_EPOCH;
    f.store.put_subject(unrotated.clone()).await.unwrap();
    let before = f.provider.requests.load(Ordering::SeqCst);
    assert_eq!(
        f.auth.verify_human_state(&mut unrotated).await.err(),
        Some(CommandAuthorizationError::Revoked)
    );
    assert_eq!(f.provider.requests.load(Ordering::SeqCst), before);
}

#[tokio::test]
async fn non_successor_change_during_retry_always_returns_revoked() {
    for remove_tokens in [false, true] {
        let f = DeferredFixture::new().await;
        let mut state = f.seed().await;
        let authority = f
            .auth
            .personal_command_authority(&caller(), INITIAL)
            .await
            .unwrap();
        let command = envelope(
            authority,
            AgentOwner::Person {
                subject: caller().subject,
            },
        );
        let original = f
            .hold_introspection(StatusCode::OK, &["cma:sandbox:use"])
            .await;
        let auth = f.auth.clone();
        let pending = tokio::spawn(async move { auth.authorize_command(&command).await });
        reached(&original).await;
        advance(&mut state, ROTATED);
        f.store.put_subject(state.clone()).await.unwrap();
        let retry_gate = f
            .hold_introspection(StatusCode::OK, &["cma:sandbox:use"])
            .await;
        original.release.notify_one();
        reached(&retry_gate).await;
        if remove_tokens {
            advance(&mut state, SECOND_ROTATED);
            state.tokens = None;
            f.store.put_subject(state).await.unwrap();
        } else {
            f.seed().await;
        }
        f.set_introspection(StatusCode::OK, &["cma:sandbox:use"])
            .await;
        retry_gate.release.notify_one();
        assert_eq!(
            pending.await.unwrap(),
            Err(CommandAuthorizationError::Revoked),
            "remove_tokens={remove_tokens}"
        );
    }
}

#[tokio::test]
async fn second_durable_rotation_refuses_without_publishing_candidate_custody() {
    let fixture = DeferredFixture::new().await;
    let mut stored = fixture.seed().await;
    let mut retained = stored.clone();
    let original_generation = retained.token_generation;
    let first_read = fixture
        .hold_introspection(StatusCode::OK, &["cma:sandbox:use"])
        .await;
    let auth = fixture.auth.clone();
    let pending = tokio::spawn(async move {
        let refusal = auth.verify_human_state(&mut retained).await.err();
        (refusal, retained)
    });
    reached(&first_read).await;
    advance(&mut stored, ROTATED);
    fixture.store.put_subject(stored.clone()).await.unwrap();
    let retry_read = fixture
        .hold_introspection(StatusCode::OK, &["cma:sandbox:use"])
        .await;
    first_read.release.notify_one();
    reached(&retry_read).await;
    advance(&mut stored, SECOND_ROTATED);
    fixture.store.put_subject(stored).await.unwrap();
    fixture
        .set_introspection(StatusCode::OK, &["cma:sandbox:use"])
        .await;
    retry_read.release.notify_one();

    let (refusal, retained) = pending.await.unwrap();
    assert_eq!(refusal, Some(CommandAuthorizationError::Unavailable));
    assert_eq!(retained.token_generation, original_generation);
    assert_eq!(
        retained.tokens.as_ref().unwrap().access_token.expose(),
        INITIAL
    );
}

#[tokio::test]
async fn rotation_retry_shares_one_provider_verification_deadline() {
    let f = DeferredFixture::new().await;
    let mut state = f.seed().await;
    let authority = f
        .auth
        .personal_command_authority(&caller(), INITIAL)
        .await
        .unwrap();
    let command = envelope(
        authority,
        AgentOwner::Person {
            subject: caller().subject,
        },
    );
    let original = f
        .hold_introspection(StatusCode::OK, &["cma:sandbox:use"])
        .await;
    let auth = f.auth.clone();
    let pending = tokio::spawn(async move { auth.authorize_command(&command).await });
    reached(&original).await;
    advance(&mut state, ROTATED);
    f.store.put_subject(state).await.unwrap();
    let retry_gate = f
        .hold_introspection(StatusCode::OK, &["cma:sandbox:use"])
        .await;
    original.release.notify_one();
    reached(&retry_gate).await;
    tokio::time::pause();
    tokio::time::advance(
        cookie_authorization::PROVIDER_VERIFICATION_TIMEOUT + std::time::Duration::from_millis(50),
    )
    .await;
    let result = pending.await.unwrap();
    tokio::time::resume();
    retry_gate.release.notify_one();
    assert_eq!(result, Err(CommandAuthorizationError::Unavailable));
}

#[derive(Clone, Copy, Debug)]
enum NonSuccessor {
    NewIncarnation,
    RemovedTokens,
    DeletedSubject,
    ExpiredSuccessor,
    SameGeneration,
    RestrictedToken,
    ReducedPermissions,
}

#[tokio::test]
async fn non_successor_changes_and_reduced_permissions_always_return_revoked() {
    for case in [
        NonSuccessor::NewIncarnation,
        NonSuccessor::RemovedTokens,
        NonSuccessor::DeletedSubject,
        NonSuccessor::ExpiredSuccessor,
        NonSuccessor::SameGeneration,
        NonSuccessor::RestrictedToken,
        NonSuccessor::ReducedPermissions,
    ] {
        let f = DeferredFixture::new().await;
        let mut state = f.seed().await;
        let authority = f
            .auth
            .personal_command_authority(&caller(), INITIAL)
            .await
            .unwrap();
        let command = envelope(
            authority,
            AgentOwner::Person {
                subject: caller().subject,
            },
        );
        let original = f
            .hold_introspection(StatusCode::OK, &["cma:sandbox:use"])
            .await;
        let auth = f.auth.clone();
        let pending = tokio::spawn(async move { auth.authorize_command(&command).await });
        reached(&original).await;
        match case {
            NonSuccessor::NewIncarnation => {
                f.seed().await;
            }
            NonSuccessor::RemovedTokens => {
                advance(&mut state, ROTATED);
                state.tokens = None;
                f.store.put_subject(state).await.unwrap();
            }
            NonSuccessor::DeletedSubject => {
                f.store.remove_subject(&SubjectId::new("owner")).await;
            }
            NonSuccessor::ExpiredSuccessor => {
                advance(&mut state, ROTATED);
                state.tokens.as_mut().unwrap().expires_at = SystemTime::UNIX_EPOCH;
                f.store.put_subject(state).await.unwrap();
            }
            NonSuccessor::SameGeneration => {
                state.revision += 1;
                state.tokens.as_mut().unwrap().access_token = SecretValue::new(ROTATED.into());
                f.store.put_subject(state).await.unwrap();
            }
            NonSuccessor::RestrictedToken => {
                advance(&mut state, &restricted_jwt(json!({"delegated": true})));
                f.store.put_subject(state).await.unwrap();
            }
            NonSuccessor::ReducedPermissions => {
                advance(&mut state, ROTATED);
                f.store.put_subject(state).await.unwrap();
                f.set_introspection(StatusCode::OK, &[]).await;
            }
        }
        let before_release = f.provider.requests.load(Ordering::SeqCst);
        if !matches!(case, NonSuccessor::ReducedPermissions) {
            f.set_introspection(StatusCode::OK, &["cma:sandbox:use"])
                .await;
        }
        original.release.notify_one();
        assert_eq!(
            pending.await.unwrap(),
            Err(CommandAuthorizationError::Revoked),
            "case={case:?}"
        );
        if !matches!(case, NonSuccessor::ReducedPermissions) {
            assert_eq!(
                f.provider.requests.load(Ordering::SeqCst),
                before_release,
                "case={case:?} must not trigger retry provider IO"
            );
        }
    }
}

#[tokio::test]
async fn second_rotation_and_dependency_failures_fail_closed_with_unavailable() {
    let f = DeferredFixture::new().await;
    let mut state = f.seed().await;
    let authority = f
        .auth
        .personal_command_authority(&caller(), INITIAL)
        .await
        .unwrap();
    let command = envelope(
        authority,
        AgentOwner::Person {
            subject: caller().subject,
        },
    );
    let original = f
        .hold_introspection(StatusCode::OK, &["cma:sandbox:use"])
        .await;
    let auth = f.auth.clone();
    let cmd = command.clone();
    let pending = tokio::spawn(async move { auth.authorize_command(&cmd).await });
    reached(&original).await;
    advance(&mut state, ROTATED);
    f.store.put_subject(state.clone()).await.unwrap();
    let retry_gate = f
        .hold_introspection(StatusCode::OK, &["cma:sandbox:use"])
        .await;
    original.release.notify_one();
    reached(&retry_gate).await;
    advance(&mut state, SECOND_ROTATED);
    f.store.put_subject(state.clone()).await.unwrap();
    let calls_at_retry = f.provider.requests.load(Ordering::SeqCst);
    f.set_introspection(StatusCode::OK, &["cma:sandbox:use"])
        .await;
    retry_gate.release.notify_one();
    assert_eq!(
        pending.await.unwrap(),
        Err(CommandAuthorizationError::Unavailable)
    );
    assert_eq!(f.provider.requests.load(Ordering::SeqCst), calls_at_retry);

    for fail_store in [false, true] {
        let f = DeferredFixture::new().await;
        let mut state = f.seed().await;
        let authority = f
            .auth
            .personal_command_authority(&caller(), INITIAL)
            .await
            .unwrap();
        let command = envelope(
            authority,
            AgentOwner::Person {
                subject: caller().subject,
            },
        );
        let original = f
            .hold_introspection(StatusCode::OK, &["cma:sandbox:use"])
            .await;
        let auth = f.auth.clone();
        let pending = tokio::spawn(async move { auth.authorize_command(&command).await });
        reached(&original).await;
        if fail_store {
            f.store.set_unavailable(true);
        } else {
            advance(&mut state, ROTATED);
            f.store.put_subject(state).await.unwrap();
            f.set_introspection(StatusCode::SERVICE_UNAVAILABLE, &[])
                .await;
        }
        original.release.notify_one();
        assert_eq!(
            pending.await.unwrap(),
            Err(CommandAuthorizationError::Unavailable),
            "fail_store={fail_store}"
        );
    }
}

fn restricted_jwt(claims: Value) -> String {
    format!(
        "e30.{}.signature",
        base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(serde_json::to_vec(&claims).unwrap())
    )
}

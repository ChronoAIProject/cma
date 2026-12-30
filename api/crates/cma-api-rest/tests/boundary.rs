use cma_api_rest::parse_entity_tag;

type ParseEntityTag = fn(&[u8]) -> Option<(&[u8], &[u8])>;

#[test]
fn entity_tag_returns_the_exact_quoted_tag_and_suffix() {
    let parse: ParseEntityTag = parse_entity_tag;
    let cases: &[(&[u8], &[u8], &[u8])] = &[
        (b"\"\"", b"\"\"", b""),
        (b"W/\"\"", b"\"\"", b""),
        (b"\"\"\"", b"\"\"", b"\""),
        (b"W/\"A#~\x80\xff\", \"Z\"", b"\"A#~\x80\xff\"", b", \"Z\""),
        (b"\"a,b\\c\"W/\"other\"", b"\"a,b\\c\"", b"W/\"other\""),
        (b"\"!\"\x00\x7f", b"\"!\"", b"\x00\x7f"),
        (b"\"x\\\"tail", b"\"x\\\"", b"tail"),
    ];
    for &(input, tag, rest) in cases {
        assert_eq!(parse(input), Some((tag, rest)), "{input:?}");
    }

    for byte in u8::MIN..=u8::MAX {
        let input = [b'"', byte, b'"'];
        let expected = match byte {
            34 => Some((&input[..2], &input[2..])),
            33 | 35..=126 | 128..=255 => Some((&input[..], &input[3..])),
            _ => None,
        };
        assert_eq!(parse(&input), expected, "byte {byte:#04x}");
    }

    let refused: &[&[u8]] = &[
        b"",
        b"W",
        b"W/",
        b"W/\"",
        b"W/W/\"x\"",
        b"w/\"x\"",
        b"W \"x\"",
        b"W/ \"x\"",
        b" \"x\"",
        b"\"x",
        b"\"ok then bad\x7f\"",
        b"\"ok then bad\x00\"",
    ];
    for &input in refused {
        assert_eq!(parse(input), None, "{input:?}");
    }
}

use axum::{
    body::to_bytes,
    extract::FromRequestParts,
    http::{header, HeaderMap, HeaderValue, Request, StatusCode},
    response::IntoResponse,
};
use cma_api_rest::{
    cached_document::CachedDocument,
    operator_key_valid,
    rest::{pagination::PageParams, IdempotencyKey, IdempotencyProblem},
};
use serde_json::json;

#[tokio::test]
async fn authenticated_request_preserves_identity_and_uses_default_deny() {
    use axum::extract::OptionalFromRequestParts;
    use cma_api_rest::{AuthenticatedCaller, AuthenticatedSubject};
    use cma_types::{Authorization, Capability, SubjectId};

    let authority = Authorization::new([Capability::ReadActivityLog]);
    for supplied in [None, Some(authority.clone())] {
        let mut request = Request::new(());
        request
            .extensions_mut()
            .insert(AuthenticatedSubject(SubjectId::new("fixture-subject")));
        if let Some(supplied) = supplied.clone() {
            request.extensions_mut().insert(supplied);
        }
        let (mut parts, _) = request.into_parts();
        let AuthenticatedCaller(caller) =
            <AuthenticatedCaller as FromRequestParts<()>>::from_request_parts(&mut parts, &())
                .await
                .unwrap();
        let optional = <AuthenticatedCaller as OptionalFromRequestParts<()>>::from_request_parts(
            &mut parts,
            &(),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(optional.0, caller);
        assert_eq!(caller.subject.as_str(), "fixture-subject");
        assert_eq!(
            caller.authorization,
            supplied.unwrap_or_else(Authorization::none)
        );
    }

    let mut request = Request::new(());
    request.extensions_mut().insert(authority);
    let (mut parts, _) = request.into_parts();
    assert!(
        <AuthenticatedCaller as OptionalFromRequestParts<()>>::from_request_parts(&mut parts, &())
            .await
            .unwrap()
            .is_none()
    );
    let rejection =
        <AuthenticatedCaller as FromRequestParts<()>>::from_request_parts(&mut parts, &())
            .await
            .unwrap_err();
    let response = rejection.into_response();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let bytes = to_bytes(response.into_body(), 4_096).await.unwrap();
    let problem: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(problem["code"], "not_authenticated");
}

#[tokio::test]
async fn resource_caller_preserves_context_and_refuses_mismatched_authority() {
    use axum::extract::OptionalFromRequestParts;
    use cma_api_rest::{AuthenticatedResourceCaller, AuthenticatedSubject, DelegatedCredential};
    use cma_types::{Authorization, Caller, Capability, SubjectId};
    use layer2_core::resource_access::{
        CallerContext, CredentialContext, CredentialSource, ResourceActor,
    };

    let subject = SubjectId::new("actor-a");
    let authority = Authorization::new([Capability::UseOwnSandboxes]);
    let context = CallerContext {
        credential_source: CredentialSource::Retained,
        caller: Caller::new(subject.clone(), authority.clone()),
        credential: CredentialContext {
            issuer: "fixture-issuer".into(),
            subject: subject.clone(),
            credential_id: "fixture-credential".into(),
        },
        actor: ResourceActor::Human {
            subject: subject.clone(),
        },
        memberships: vec![],
    };
    let mut request = Request::new(());
    request
        .extensions_mut()
        .insert(AuthenticatedSubject(subject.clone()));
    request.extensions_mut().insert(authority);
    let (mut parts, _) = request.into_parts();

    let missing =
        <AuthenticatedResourceCaller as OptionalFromRequestParts<()>>::from_request_parts(
            &mut parts,
            &(),
        )
        .await
        .unwrap();
    assert!(missing.is_none());
    let refused =
        <AuthenticatedResourceCaller as FromRequestParts<()>>::from_request_parts(&mut parts, &())
            .await
            .unwrap_err();
    assert_eq!(refused.into_response().status(), StatusCode::UNAUTHORIZED);

    parts.extensions.insert(context.clone());
    let without_credential =
        <AuthenticatedResourceCaller as FromRequestParts<()>>::from_request_parts(&mut parts, &())
            .await
            .unwrap();
    assert_eq!(without_credential.context, context);
    assert!(without_credential.credential.is_none());

    parts
        .extensions
        .insert(DelegatedCredential::new("test-delegation".into()));
    let supplied =
        <AuthenticatedResourceCaller as OptionalFromRequestParts<()>>::from_request_parts(
            &mut parts,
            &(),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(supplied.context, context);
    assert_eq!(supplied.credential.unwrap().value(), "test-delegation");

    let mut mismatched_authority = context.clone();
    mismatched_authority.caller.authorization = Authorization::none();
    let mut invalid_principal = context.clone();
    invalid_principal.credential.issuer.clear();
    let mut different_subject = context.clone();
    let other = SubjectId::new("actor-b");
    different_subject.caller.subject = other.clone();
    different_subject.credential.subject = other.clone();
    different_subject.actor = ResourceActor::Human { subject: other };
    for mismatched in [mismatched_authority, invalid_principal, different_subject] {
        parts.extensions.insert(mismatched);
        let refused =
            <AuthenticatedResourceCaller as OptionalFromRequestParts<()>>::from_request_parts(
                &mut parts,
                &(),
            )
            .await
            .unwrap_err();
        assert_eq!(refused.into_response().status(), StatusCode::UNAUTHORIZED);
    }

    parts.extensions.insert(context);
    parts.extensions.remove::<AuthenticatedSubject>();
    let refused =
        <AuthenticatedResourceCaller as OptionalFromRequestParts<()>>::from_request_parts(
            &mut parts,
            &(),
        )
        .await
        .unwrap_err();
    let response = refused.into_response();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let bytes = to_bytes(response.into_body(), 4_096).await.unwrap();
    let problem: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(problem["code"], "not_authenticated");
}

#[tokio::test]
async fn account_deletion_preserves_authority_and_input_refusal_order() {
    use std::sync::Arc;

    use axum::{body::Body, http::Method};
    use cma_api_rest::{rest::account_deletion_router, AuthMethod, AuthenticatedSubject};
    use cma_types::SubjectId;
    use layer2_core::account_deletion::{
        AccountDeletionService, AvailableAccounts, MemoryAccountDeletionStore,
        OwnerSessionAuthority,
    };
    use tower::ServiceExt;

    let router = account_deletion_router(Arc::new(AccountDeletionService::new(
        Arc::new(MemoryAccountDeletionStore::default()),
        Arc::new(AvailableAccounts),
        true,
    )));
    let send = |method, key: Option<&str>, body: &'static str, delegated, owner: Option<&str>| {
        let mut builder = Request::builder()
            .method(method)
            .uri("/api/v1/account/deletion")
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(key) = key {
            builder = builder.header("Idempotency-Key", key);
        }
        let mut request = builder.body(Body::from(body)).unwrap();
        request
            .extensions_mut()
            .insert(AuthenticatedSubject(SubjectId::new("account-owner")));
        if let Some(owner) = owner {
            request
                .extensions_mut()
                .insert(OwnerSessionAuthority::verified_personal(SubjectId::new(
                    owner,
                )));
        }
        if delegated {
            request.extensions_mut().insert(AuthMethod::BindingKey {
                binding_id: "fixture-binding".into(),
            });
        }
        let router = router.clone();
        async move {
            let response = router.oneshot(request).await.unwrap();
            assert_eq!(
                response.headers()[header::CACHE_CONTROL],
                "private, no-store"
            );
            let status = response.status();
            let bytes = to_bytes(response.into_body(), 16_384).await.unwrap();
            let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            (status, body)
        }
    };

    let owner = Some("account-owner");
    let accepted = r#"{"acknowledge":"irreversible"}"#;
    let upper_case = r#"{"acknowledge":"Irreversible"}"#;
    for (method, key, body, delegated, evidence, status, code) in [
        (
            Method::POST,
            None,
            "{",
            true,
            owner,
            403,
            "account_deletion_requires_owner_session",
        ),
        (
            Method::POST,
            None,
            "{",
            false,
            None,
            400,
            "missing_idempotency_key",
        ),
        (
            Method::POST,
            Some("delete"),
            "{",
            false,
            None,
            400,
            "invalid_json",
        ),
        (
            Method::POST,
            Some("delete"),
            upper_case,
            false,
            Some("other-owner"),
            403,
            "account_deletion_requires_owner_session",
        ),
        (
            Method::POST,
            Some("delete"),
            upper_case,
            false,
            owner,
            422,
            "account_deletion_acknowledgement_required",
        ),
        (
            Method::GET,
            None,
            "",
            true,
            owner,
            403,
            "account_deletion_requires_owner_session",
        ),
        (
            Method::GET,
            None,
            "",
            false,
            None,
            403,
            "account_deletion_requires_owner_session",
        ),
        (
            Method::GET,
            None,
            "",
            false,
            owner,
            404,
            "account_deletion_not_found",
        ),
    ] {
        let (actual_status, actual) = send(method, key, body, delegated, evidence).await;
        assert_eq!(actual_status.as_u16(), status);
        assert_eq!(actual["code"], code);
    }
    let (status, receipt) = send(Method::POST, Some("delete"), accepted, false, owner).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(receipt["status"], "running");
    assert_eq!(receipt["step"], "inventory");
    assert_eq!(
        send(Method::POST, Some("delete"), accepted, false, owner).await,
        (StatusCode::ACCEPTED, receipt.clone())
    );
    assert_eq!(
        send(Method::GET, None, "", false, owner).await,
        (StatusCode::OK, receipt)
    );
}

#[tokio::test]
async fn account_deletion_problem_preserves_exact_http_metadata() {
    use cma_api_rest::rest::account_deletion_problem;
    use layer2_core::account_deletion::AccountDeletionError::*;

    let durable_state = (
        503,
        "store-failed",
        "store_failed",
        "Account deletion state is temporarily unavailable.",
    );
    let cases = [
        (RecoveryRequired, (409, "idempotency-recovery-required", "idempotency_recovery_required",
            "Replay this request with the same Idempotency-Key to reconcile its durable acceptance.")),
        (Unavailable, (503, "account-deletion-unavailable", "account_deletion_unavailable",
            "Account deletion is not enabled.")),
        (AcknowledgementRequired, (422, "account-deletion-acknowledgement-required",
            "account_deletion_acknowledgement_required", "Acknowledge irreversible deletion before requesting it.")),
        (RequiresOwnerSession, (403, "account-deletion-requires-owner-session",
            "account_deletion_requires_owner_session", "Account deletion requires a verified human owner session.")),
        (NotFound, (404, "account-deletion-not-found", "account_deletion_not_found",
            "No account deletion request exists.")),
        (InProgress, (403, "account-deletion-in-progress", "account_deletion_in_progress",
            "Account deletion is in progress.")),
        (InvalidIdempotencyKey, (400, "invalid-idempotency-key", "invalid_idempotency_key",
            "Idempotency-Key must contain between 1 and 255 visible ASCII bytes.")),
        (Invalid, durable_state),
        (Conflict, durable_state),
        (StaleFence, durable_state),
        (Store("fixture store detail".into()), durable_state),
    ];

    for (error, (status, slug, code, detail)) in cases {
        let response = account_deletion_problem(error);
        assert_eq!(response.status().as_u16(), status);
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "application/problem+json"
        );
        let body = to_bytes(response.into_body(), 4_096).await.unwrap();
        let problem: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(problem["status"], status);
        assert_eq!(problem["code"], code);
        assert_eq!(problem["title"], slug.replace('-', " "));
        assert_eq!(problem["detail"], detail);
        assert_eq!(
            problem["type"],
            format!("https://spec.chrono-ai.fun/cma/1.0/problems/{slug}")
        );
    }
}

#[tokio::test(start_paused = true)]
async fn capacity_recovery_rejects_scoped_credentials_and_foreign_request_identity() {
    use std::{
        sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        },
        time::{Duration, SystemTime},
    };

    use axum::{body::Body, http::Method};
    use cma_api_rest::{
        rest::agent_capacity_recovery_commands_router, AuthMethod, AuthenticatedSubject,
    };
    use cma_types::{AgentId, Authorization, Caller, SubjectId};
    use layer2_core::{
        resource_access::{CallerContext, CredentialContext, CredentialSource, ResourceActor},
        sandbox::agent_capacity_recovery::{
            commands::{CapacityRecoveryCommands, RecoveryStatus},
            ports::{CommitOutcome, RecoveryError},
            state::{RecoveryRequest, RecoveryWork},
            CapacityRecoveryDisposition,
        },
    };
    use tokio::sync::oneshot;
    use tower::ServiceExt;

    #[derive(Default)]
    struct RecoveryCommands {
        status_calls: AtomicUsize,
        status_refusal: std::sync::Mutex<Option<RecoveryError>>,
        status_wait: std::sync::Mutex<Option<oneshot::Receiver<()>>>,
    }

    #[async_trait::async_trait]
    impl CapacityRecoveryCommands for RecoveryCommands {
        async fn status(
            &self,
            caller: &Caller,
            agent_id: &AgentId,
            request: Option<&RecoveryRequest>,
        ) -> Result<RecoveryStatus, RecoveryError> {
            assert_eq!(caller.subject.as_str(), "recovery-owner");
            assert_eq!(agent_id.as_str(), "recovery-agent");
            if let Some(request) = request {
                assert_eq!(request.agent_id, *agent_id);
                assert_eq!(request.failure_seq, 7);
            }
            self.status_calls.fetch_add(1, Ordering::Relaxed);
            let status_wait = self.status_wait.lock().unwrap().take();
            if let Some(wait) = status_wait {
                wait.await.unwrap();
            }
            if let Some(error) = self.status_refusal.lock().unwrap().take() {
                return Err(error);
            }
            Ok(RecoveryStatus {
                agent_id: agent_id.clone(),
                disposition: CapacityRecoveryDisposition::EvidenceRequired,
                phase: None,
                attempts: 0,
                retry_at: None,
                operation_key: None,
            })
        }

        async fn admit(
            &self,
            _: &Caller,
            _: &RecoveryRequest,
        ) -> Result<CommitOutcome<RecoveryWork>, RecoveryError> {
            panic!("the status route must not admit work")
        }

        async fn resume(
            &self,
            _: &Caller,
            _: &RecoveryRequest,
        ) -> Result<CommitOutcome<RecoveryWork>, RecoveryError> {
            panic!("the status route must not resume work")
        }
    }

    let service = Arc::new(RecoveryCommands::default());
    let router = agent_capacity_recovery_commands_router(service.clone());
    let owner = SubjectId::new("recovery-owner");
    let request =
        |body: Option<serde_json::Value>, source: Option<CredentialSource>, binding: bool| {
            let mut builder = Request::builder();
            if body.is_some() {
                builder = builder
                    .method(Method::POST)
                    .uri("/api/v1/agents/recovery-agent/capacity-recovery/status")
                    .header(header::CONTENT_TYPE, "application/json");
            } else {
                builder = builder.uri("/api/v1/agents/recovery-agent/capacity-recovery");
            }
            let mut request = builder
                .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
                .unwrap();
            request
                .extensions_mut()
                .insert(AuthenticatedSubject(owner.clone()));
            if let Some(source) = source {
                request.extensions_mut().insert(CallerContext {
                    credential_source: source,
                    caller: Caller::new(owner.clone(), Authorization::none()),
                    credential: CredentialContext {
                        issuer: "fixture-issuer".into(),
                        subject: owner.clone(),
                        credential_id: "fixture-recovery".into(),
                    },
                    actor: ResourceActor::Human {
                        subject: owner.clone(),
                    },
                    memberships: vec![],
                });
            }
            if binding {
                request.extensions_mut().insert(AuthMethod::BindingKey {
                    binding_id: "fixture-binding".into(),
                });
            }
            request
        };
    let now = SystemTime::now();
    let valid = json!({
        "agent_id": "recovery-agent",
        "creation_key": "original",
        "creation_fingerprint": "a".repeat(64),
        "failure_seq": 7,
        "requested_at": "2026-01-01T00:00:00Z",
    });
    for (source, binding) in [
        (None, true),
        (Some(CredentialSource::Binding), false),
        (
            Some(CredentialSource::RequestBoundRead {
                expires_at: now + Duration::from_secs(60),
            }),
            false,
        ),
        (
            Some(CredentialSource::Independent {
                expires_at: Some(SystemTime::UNIX_EPOCH),
            }),
            false,
        ),
    ] {
        let response = router
            .clone()
            .oneshot(request(Some(valid.clone()), source, binding))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        let body = to_bytes(response.into_body(), 4_096).await.unwrap();
        let problem: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(problem["code"], "capacity_recovery_unavailable");
    }
    for (key, value) in [
        ("agent_id", json!("other-agent")),
        ("failure_seq", json!(0)),
    ] {
        let mut body = valid.clone();
        body[key] = value;
        let response = router
            .clone()
            .oneshot(request(Some(body), None, false))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = to_bytes(response.into_body(), 4_096).await.unwrap();
        let problem: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(problem["code"], "invalid_recovery_request");
    }
    assert_eq!(service.status_calls.load(Ordering::Relaxed), 0);
    let live = CredentialSource::Independent {
        expires_at: Some(now + Duration::from_secs(60)),
    };
    let response = router
        .clone()
        .oneshot(request(Some(valid), Some(live), false))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 4_096).await.unwrap();
    let status: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(status["agent_id"], "recovery-agent");
    let response = router.clone().oneshot(request(None, None, false)).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(service.status_calls.load(Ordering::Relaxed), 2);

    let (release_status, wait) = oneshot::channel();
    *service.status_wait.lock().unwrap() = Some(wait);
    let live = CredentialSource::Independent {
        expires_at: Some(SystemTime::now() + Duration::from_secs(60)),
    };
    let response = tokio::time::timeout(
        Duration::from_secs(120),
        router.clone().oneshot(request(None, Some(live), false)),
    )
    .await
    .expect("the command must stop when the credential expires")
    .unwrap();
    assert_eq!(service.status_calls.load(Ordering::Relaxed), 3);
    assert!(
        release_status.is_closed(),
        "the pending status command must be dropped"
    );
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "private, no-store"
    );
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "application/problem+json"
    );
    let body = to_bytes(response.into_body(), 4_096).await.unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
        json!({
            "type": "https://spec.chrono-ai.fun/cma/1.0/problems/capacity-recovery",
            "title": "capacity recovery",
            "status": 503,
            "code": "capacity_recovery_unavailable",
            "detail": "Retry the unchanged original request to reconcile its outcome.",
        }),
    );

    for (refusal, status, code, detail) in [
        (RecoveryError::Unauthorized, 404, "capacity_recovery_unavailable", "Agent recovery is unavailable."),
        (RecoveryError::Disabled, 409, "capacity_recovery_disabled", "New capacity recovery admission is disabled."),
        (RecoveryError::Unavailable, 503, "capacity_recovery_unavailable", "Retry the unchanged original request to reconcile its outcome."),
        (RecoveryError::WorkspaceCapacityFull { limit: 9, live: 13 }, 409, "capacity_recovery_workspace_full", "Workspace Agent capacity is full. Retry the unchanged original request when a slot is available."),
        (RecoveryError::Conflict, 409, "capacity_recovery_conflict", "Current recovery prerequisites do not permit this operation."),
        (RecoveryError::InvalidEvidence, 409, "capacity_recovery_conflict", "Current recovery prerequisites do not permit this operation."),
        (RecoveryError::Disposition(CapacityRecoveryDisposition::ParentNotReady), 409, "capacity_recovery_conflict", "Current recovery prerequisites do not permit this operation."),
    ] {
        let live = CredentialSource::Independent {
            expires_at: Some(SystemTime::now() + Duration::from_secs(60)),
        };
        for source in [None, Some(live)] {
            *service.status_refusal.lock().unwrap() = Some(refusal.clone());
            let response = router
                .clone()
                .oneshot(request(None, source, false))
                .await
                .unwrap();
            assert_eq!(response.status().as_u16(), status);
            assert_eq!(
                response.headers()[header::CONTENT_TYPE],
                "application/problem+json",
            );
            let body = to_bytes(response.into_body(), 4_096).await.unwrap();
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
                json!({
                    "type": "https://spec.chrono-ai.fun/cma/1.0/problems/capacity-recovery",
                    "title": "capacity recovery",
                    "status": status,
                    "code": code,
                    "detail": detail,
                }),
            );
        }
    }
}

#[test]
fn admin_admission_command_preserves_authority_service_and_json_precedence() {
    use cma_api_rest::plan_admin_admission_command;
    use cma_types::CoreError;

    for service in [None, Some("exact service")] {
        for body in [None, Some((41u64, "exact reason"))] {
            assert_eq!(
                plan_admin_admission_command(
                    Err(CoreError::Forbidden),
                    service,
                    body,
                    "service unavailable",
                    "invalid body",
                ),
                Err(CoreError::Forbidden),
            );
        }
    }
    let run = |service, body| {
        plan_admin_admission_command(Ok(()), service, body, "service unavailable", "invalid body")
    };
    assert_eq!(
        run(None, None),
        Err(CoreError::RuntimeUnavailable("service unavailable".into()))
    );
    assert_eq!(
        run(None, Some((41, "exact reason"))),
        Err(CoreError::RuntimeUnavailable("service unavailable".into()))
    );
    assert_eq!(
        run(Some("exact service"), None),
        Err(CoreError::InvalidRequest("invalid body".into()))
    );
    assert_eq!(
        run(Some("exact service"), Some((41, "exact reason"))),
        Ok(("exact service", (41, "exact reason")))
    );
}

#[test]
fn activity_cursor_binds_the_filter_and_preserves_the_exact_position() {
    use cma_api_rest::{
        activity_cursor_evidence, activity_cursor_position, activity_filter_query, ActivityCursor,
    };
    use cma_types::{ActivityAction, ActivityChannel, ActivityQuery, ActivityResult, SubjectId};

    let query = ActivityQuery {
        actor: Some(SubjectId::new("operator")),
        action: Some(ActivityAction::Read),
        result: Some(ActivityResult::Refused),
        channel: Some(ActivityChannel::Web),
        recorded_from: Some("2026-01-01T00:00:00Z".into()),
        recorded_before: Some("2026-02-01T00:00:00Z".into()),
        exclude_successful_reads: true,
        requests_only: true,
        limit: 2,
        cursor: Some("123:act_fixture".into()),
    };
    assert_eq!(
        activity_filter_query(query.clone()),
        ActivityQuery {
            limit: 50,
            cursor: None,
            ..query.clone()
        },
    );
    let cursor = "v2:filtré:123:act_fixture";
    assert_eq!(
        activity_cursor_evidence(cursor.as_bytes()),
        ActivityCursor::Versioned {
            binding: "filtré".as_bytes(),
            position_start: 11,
        },
    );
    assert_eq!(
        activity_cursor_position(
            &query,
            "filtré".as_bytes(),
            activity_cursor_evidence(cursor.as_bytes()),
        ),
        Some(11),
    );
    assert_eq!(
        activity_cursor_position(
            &query,
            b"other",
            activity_cursor_evidence(cursor.as_bytes())
        ),
        None,
    );
    assert_eq!(
        activity_cursor_evidence(b"v2::"),
        ActivityCursor::Versioned {
            binding: b"",
            position_start: 4
        },
    );
    assert_eq!(
        activity_cursor_evidence(b"v2:binding"),
        ActivityCursor::Malformed
    );
    assert_eq!(
        activity_cursor_evidence(b"V2:binding:"),
        ActivityCursor::Legacy
    );
    assert_eq!(
        activity_cursor_position(&query, b"", ActivityCursor::Legacy),
        None
    );
    assert_eq!(
        activity_cursor_position(&ActivityQuery::default(), b"", ActivityCursor::Legacy),
        Some(0),
    );
    assert_eq!(
        activity_cursor_position(&ActivityQuery::default(), b"", ActivityCursor::Malformed),
        None,
    );
}

#[test]
fn native_endpoint_requires_canonical_authority_and_local_plain_http() {
    use cma_api_rest::{native_endpoint_allowed, NativeEndpointFacts, NativeEndpointIp};

    let endpoint = b"https://gateway.example/mcp";
    let https = NativeEndpointFacts {
        normalized: endpoint,
        host: Some("gateway.example"),
        host_ip: None,
        scheme: "https",
        username: "",
        password: None,
        query: None,
        fragment: None,
        port: None,
    };
    assert!(native_endpoint_allowed(endpoint, https));
    let max = [b'a'; 2_048];
    let oversized = [b'a'; 2_049];
    for (text, accepted) in [(&max[..], true), (&oversized[..], false)] {
        let facts = NativeEndpointFacts {
            normalized: text,
            ..https
        };
        assert_eq!(native_endpoint_allowed(text, facts), accepted);
    }

    let mut localhost_v6 = [0; 16];
    localhost_v6[15] = 1;
    let mut remote_v6 = localhost_v6;
    remote_v6[15] = 2;
    let mut mapped = localhost_v6;
    mapped[10] = 255;
    mapped[11] = 255;
    mapped[12] = 127;

    use NativeEndpointIp::{V4, V6};
    for (host, host_ip, accepted) in [
        ("127.0.0.1", Some(V4([127, 0, 0, 1])), true),
        ("127.255.255.254", Some(V4([127, 255, 255, 254])), true),
        ("126.255.255.255", Some(V4([126, 255, 255, 255])), false),
        ("128.0.0.1", Some(V4([128, 0, 0, 1])), false),
        ("[::1]", Some(V6(localhost_v6)), true),
        ("[::2]", Some(V6(remote_v6)), false),
        ("[::ffff:7f00:1]", Some(V6(mapped)), false),
        ("localhost", None, false),
    ] {
        let text = format!("http://{host}/mcp");
        let facts = NativeEndpointFacts {
            normalized: text.as_bytes(),
            host: Some(host),
            scheme: "http",
            host_ip,
            ..https
        };
        assert_eq!(
            native_endpoint_allowed(text.as_bytes(), facts),
            accepted,
            "{host}"
        );
    }
    for invalid in [
        NativeEndpointFacts {
            normalized: b"https://other.example/mcp",
            ..https
        },
        NativeEndpointFacts {
            host: None,
            ..https
        },
        NativeEndpointFacts {
            scheme: "ftp",
            ..https
        },
        NativeEndpointFacts {
            username: "user",
            ..https
        },
        NativeEndpointFacts {
            password: Some(""),
            ..https
        },
        NativeEndpointFacts {
            query: Some(""),
            ..https
        },
        NativeEndpointFacts {
            fragment: Some(""),
            ..https
        },
        NativeEndpointFacts {
            port: Some(0),
            ..https
        },
    ] {
        assert!(!native_endpoint_allowed(endpoint, invalid));
    }
    let nonzero = NativeEndpointFacts {
        port: Some(1),
        ..https
    };
    assert!(native_endpoint_allowed(endpoint, nonzero));
}

#[test]
fn recovery_receipt_preserves_key_and_admitted_retry_time() {
    use cma_api_rest::{
        recovery_receipt_key, recovery_receipt_retry_at, recovery_unrecorded_commit,
        RecoveryReceiptPhase, RecoveryRequestIdentity, RecoveryUnrecordedCommit,
    };

    assert_eq!(
        recovery_unrecorded_commit(RecoveryUnrecordedCommit::Unknown),
        (202, "unknown")
    );
    assert_eq!(
        recovery_unrecorded_commit(RecoveryUnrecordedCommit::KnownAbort),
        (409, "known_abort")
    );

    let key = Some("capacity-recovery:recorded");
    let original = RecoveryRequestIdentity {
        agent_id: "agent",
        creation_key: "original",
        creation_fingerprint: "fingerprint",
        failure_seq: 7,
        requested_at: "2026-01-01T00:00:00Z",
    };
    assert_eq!(recovery_receipt_key(key, original, original), key);
    for recorded in [
        RecoveryRequestIdentity {
            agent_id: "other",
            ..original
        },
        RecoveryRequestIdentity {
            creation_key: "other",
            ..original
        },
        RecoveryRequestIdentity {
            creation_fingerprint: "other",
            ..original
        },
        RecoveryRequestIdentity {
            failure_seq: 8,
            ..original
        },
        RecoveryRequestIdentity {
            requested_at: "2026-01-01T00:00:01Z",
            ..original
        },
    ] {
        assert_eq!(recovery_receipt_key(key, original, recorded), None);
    }
    assert_eq!(recovery_receipt_key::<&str>(None, original, original), None);

    let ready_at = "2026-01-01T00:01:00Z";
    assert_eq!(
        recovery_receipt_retry_at(RecoveryReceiptPhase::Admitted, ready_at),
        Some(ready_at)
    );
    for phase in [
        RecoveryReceiptPhase::Attaching,
        RecoveryReceiptPhase::Completed,
        RecoveryReceiptPhase::Superseded,
    ] {
        assert_eq!(recovery_receipt_retry_at(phase, ready_at), None);
    }
}

#[test]
fn resource_page_preserves_default_bounds_and_refusal_order() {
    use cma_api_rest::profile_page_limit;
    assert_eq!(profile_page_limit(None, false), Some(100));
    assert_eq!(profile_page_limit(Some(1), false), Some(1));
    assert_eq!(profile_page_limit(Some(200), false), Some(200));
    assert_eq!(profile_page_limit(Some(0), false), None);
    assert_eq!(profile_page_limit(Some(201), false), None);
    assert_eq!(profile_page_limit(None, true), None);
    let first = PageParams::default().into_request().unwrap();
    assert_eq!(first.limit, 50);
    assert_eq!(first.cursor, None);
    let provided = PageParams {
        limit: Some(200),
        cursor: Some("opaque/cursor".into()),
    }
    .into_request()
    .unwrap();
    assert_eq!(provided.limit, 200);
    assert_eq!(provided.cursor.as_deref(), Some("opaque/cursor"));

    for (limit, cursor, expected) in [
        (0, "", "page limit must be between 1 and 200"),
        (201, "opaque", "page limit must be between 1 and 200"),
        (1, "", "page cursor must not be empty"),
    ] {
        let error = PageParams {
            limit: Some(limit),
            cursor: Some(cursor.into()),
        }
        .into_request()
        .unwrap_err();
        assert!(matches!(error, layer2_core::CoreError::InvalidRequest(text) if text == expected));
    }
}

#[tokio::test]
async fn entity_tag_precondition_preserves_validator_precedence() {
    let document = CachedDocument::new(&json!({"ready": true}));
    let etag = document.etag().to_str().unwrap();
    let weak = format!("W/{etag}");
    assert!(cma_api_rest::validator_fields(
        &[etag.as_bytes()],
        weak.as_bytes()
    ));
    assert!(!cma_api_rest::validator_fields(
        &[b"*", etag.as_bytes()],
        weak.as_bytes()
    ));
    let matched_and_malformed = format!("{etag}, \"not closed");
    for (validators, status) in [
        (vec![], 200),
        (vec!["\t * "], 304),
        (vec!["*", etag], 200),
        (vec![" , ", &weak, " , "], 304),
        (vec![&matched_and_malformed], 200),
        (vec![etag, "malformed"], 200),
        (vec!["malformed", etag], 200),
        (vec![etag, "malformed", etag], 200),
        (vec![etag, "*"], 200),
        (vec!["", &weak, ""], 304),
        (vec!["", "", ""], 200),
    ] {
        let mut headers = HeaderMap::new();
        for value in validators {
            headers.append(header::IF_NONE_MATCH, HeaderValue::from_str(value).unwrap());
        }
        let response = document.response(&headers);
        assert_eq!(response.status(), status);
        assert_eq!(response.headers()[header::ETAG], etag);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-cache");
        if status == 304 {
            assert!(!response.headers().contains_key(header::CONTENT_TYPE));
            assert!(to_bytes(response.into_body(), 100)
                .await
                .unwrap()
                .is_empty());
        } else {
            assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
            assert_eq!(
                to_bytes(response.into_body(), 100).await.unwrap(),
                br#"{"ready":true}"#.as_slice()
            );
        }
    }
}

#[tokio::test]
async fn operation_key_headers_preserve_wire_refusals() {
    async fn extract(values: &[&str]) -> Result<IdempotencyKey, IdempotencyProblem> {
        let mut request = Request::builder().method("POST").uri("/api/v1/agents");
        for value in values {
            request = request.header("idempotency-key", *value);
        }
        let (mut parts, ()) = request.body(()).unwrap().into_parts();
        IdempotencyKey::from_request_parts(&mut parts, &()).await
    }

    let max = "x".repeat(255);
    let over = "x".repeat(256);
    assert!(matches!(extract(&[]).await, Ok(key) if key.value().is_none()));
    assert!(matches!(extract(&["~"]).await, Ok(key) if key.value() == Some("~")));
    assert!(matches!(extract(&[&max]).await, Ok(key) if key.value() == Some(max.as_str())));
    for invalid in [
        vec![""],
        vec!["with space"],
        vec![over.as_str()],
        vec!["same", "same"],
    ] {
        assert!(matches!(
            extract(&invalid).await,
            Err(IdempotencyProblem::Invalid)
        ));
    }
    let Ok(absent) = extract(&[]).await else {
        panic!("optional key should be absent");
    };
    assert!(matches!(
        absent.into_required_value(),
        Err(IdempotencyProblem::Missing)
    ));
    assert!(cma_api_rest::key_allowed(false, false, false, true, false));
    assert!(cma_api_rest::key_allowed(true, true, true, false, true));
    assert!(!cma_api_rest::key_allowed(true, true, true, false, false));
    assert!(!cma_api_rest::key_allowed(true, true, true, true, true));
    assert!(!cma_api_rest::key_allowed(true, true, false, false, true));
    assert!(!cma_api_rest::key_allowed(true, false, true, false, true));
}

#[test]
fn operator_idempotency_key_retains_its_distinct_limit() {
    assert!(operator_key_valid(b"~"));
    assert!(operator_key_valid(&[b'A'; 128]));
    assert!(!operator_key_valid(&[b'A'; 129]));
    assert!(!operator_key_valid(b""));
    assert!(!operator_key_valid(b"only one key"));
    assert!(!operator_key_valid(b"\x80"));
}

#[tokio::test]
async fn operation_key_refusals_render_exact_status_and_problem_code() {
    for (refusal, status, slug, code, detail) in [
        (IdempotencyProblem::Missing, 400, "missing-idempotency-key", "missing_idempotency_key",
            "This operation requires an Idempotency-Key header."),
        (IdempotencyProblem::Invalid, 400, "invalid-idempotency-key", "invalid_idempotency_key",
            "Idempotency-Key must contain between 1 and 255 visible ASCII bytes."),
        (IdempotencyProblem::Pending, 409, "idempotency-in-flight", "idempotency_in_flight",
            "An operation with this Idempotency-Key is still in progress. Retry shortly."),
        (IdempotencyProblem::RecoveryRequired, 409, "idempotency-recovery-required", "idempotency_recovery_required",
            "The previous execution ended without a replay receipt. This Idempotency-Key remains fenced unless the original execution records its exact result; manual review of durable state is required."),
        (IdempotencyProblem::Reused, 422, "idempotency-key-reused", "idempotency_key_reused",
            "This Idempotency-Key already names a different request."),
    ] {
        let response = refusal.into_response();
        assert_eq!(response.status(), StatusCode::from_u16(status).unwrap());
        assert_eq!(response.headers()[header::CONTENT_TYPE], "application/problem+json");
        let bytes = to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
            json!({
                "type": format!("https://spec.chrono-ai.fun/cma/1.0/problems/{slug}"),
                "title": slug.replace('-', " "),
                "status": status,
                "detail": detail,
                "code": code
            })
        );
    }
}

#[tokio::test]
async fn http_refusal_mapping_keeps_retry_bounds_and_wire_metadata() {
    use cma_api_rest::rest::HttpProblem;

    let cases = [
        (
            HttpProblem::RequestBudgetUnavailable,
            503,
            None,
            "request_budget_unavailable",
        ),
        (HttpProblem::RequestTooLarge, 413, None, "request_too_large"),
        (
            HttpProblem::RateLimited {
                retry_after_seconds: 0,
            },
            429,
            Some("1"),
            "rate_limited",
        ),
        (
            HttpProblem::RateLimited {
                retry_after_seconds: u64::MAX,
            },
            429,
            Some("18446744073709551615"),
            "rate_limited",
        ),
        (
            HttpProblem::PublicStreamCapacityExhausted,
            429,
            Some("1"),
            "public_stream_capacity_exhausted",
        ),
        (
            HttpProblem::RuntimeRequestCapacityExhausted,
            429,
            Some("1"),
            "runtime_request_capacity_exhausted",
        ),
        (
            HttpProblem::RuntimeStreamCapacityExhausted,
            429,
            Some("1"),
            "runtime_stream_capacity_exhausted",
        ),
        (
            HttpProblem::SandboxBackendUnavailable,
            503,
            None,
            "sandbox_backend_unavailable",
        ),
        (
            HttpProblem::RelayObserverCapacityExhausted,
            429,
            Some("1"),
            "relay_observer_capacity_exhausted",
        ),
        (
            HttpProblem::RelayCapacityExhausted,
            429,
            Some("1"),
            "relay_capacity_exhausted",
        ),
        (
            HttpProblem::BufferedReadCapacityExhausted,
            429,
            Some("1"),
            "buffered_read_capacity_exhausted",
        ),
        (HttpProblem::NotFound, 404, None, "not_found"),
        (
            HttpProblem::MethodNotAllowed,
            405,
            None,
            "method_not_allowed",
        ),
    ];
    for (problem, status, retry, code) in cases {
        let response = problem.into_response();
        assert_eq!(response.status(), status);
        assert_eq!(
            response
                .headers()
                .get(header::RETRY_AFTER)
                .map(|value| value.to_str().unwrap()),
            retry
        );
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "application/problem+json"
        );
        let bytes = to_bytes(response.into_body(), 1024).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json["status"], status);
        assert_eq!(json["code"], code);
    }
}

#[test]
fn request_preferences_match_exact_public_tokens() {
    use cma_api_rest::preference::{is_whitespace, lower, matches_preference};
    use cma_api_rest::{request_preferences, tool_exit_codes};
    assert!(matches_preference(b"  RESPOND-ASYNC\t", b"respond-async"));
    assert!(!matches_preference(
        b"respond-async-extra",
        b"respond-async"
    ));
    assert!(is_whitespace(b'\t'));
    assert!(!is_whitespace(b'A'));
    assert_eq!(lower(b'Z'), b'z');
    assert_eq!(lower(b'-'), b'-');

    let mut headers = HeaderMap::new();
    assert!(!tool_exit_codes(&headers));

    headers.append(
        "prefer",
        HeaderValue::from_static("cma-tool-exit-codes-extra"),
    );
    assert!(!tool_exit_codes(&headers));

    headers.append(
        "prefer",
        HeaderValue::from_static("respond-async, CMA-TOOL-EXIT-CODES "),
    );
    assert!(tool_exit_codes(&headers));
    assert!(request_preferences(&headers, "respond-async"));
    assert!(!request_preferences(&headers, "cma-tool-output"));
    assert!(!request_preferences(
        &headers,
        "respond-async, CMA-TOOL-EXIT-CODES"
    ));
    assert!(!request_preferences(&headers, " respond-async"));
    headers.append("prefer", HeaderValue::from_static(", ,\tWAIT=2\t,"));
    assert!(request_preferences(&headers, "wait=2"));
    assert!(request_preferences(&headers, ""));
    let mut opaque = HeaderMap::new();
    opaque.insert(
        "prefer",
        HeaderValue::from_bytes(b"cma-tool-exit-codes,\xff").unwrap(),
    );
    assert!(!tool_exit_codes(&opaque));
}

#[test]
fn focused_openapi_keeps_selected_methods_and_reachable_schemas() {
    use cma_api_rest::rest::openapi::project_agent_manager;

    let retained = json!({"tags":["agents"], "responses": {
        "200": {"content": {"application/json": {"schema": {"$ref": "#/components/schemas/Agent"}}}}
    }});
    let full = json!({
        "info": {"title": "Full"},
        "paths": {
            "/agents": {"get": retained, "post": {"tags": ["other"]}},
            "/other": {"get": {"tags": ["other"]}}
        },
        "components": {"schemas": {
            "Agent": {"properties": {"owner": {"$ref": "#/components/schemas/Owner"}}},
            "Owner": {"type": "string"},
            "Other": {"type": "boolean"}
        }},
        "tags": [{"name": "agents", "description": "Agent resources"}, {"name": "other"}]
    });

    let focused = project_agent_manager(full, &[("/agents", &["get"])]);
    let methods = ["get", "post"];
    assert!(cma_api_rest::contains_method("get", &methods));
    assert!(!cma_api_rest::contains_method("get-extra", &methods));
    let selected = ["get"];
    assert!(cma_api_rest::keep_path_item(
        "parameters",
        &methods,
        &selected
    ));
    assert!(cma_api_rest::keep_path_item("x-extra", &methods, &selected));
    assert!(!cma_api_rest::keep_path_item("post", &methods, &selected));
    assert!(cma_api_rest::keep_path_item("get", &methods, &selected));
    assert!(!cma_api_rest::selected_path(
        "/agents/id",
        &[("/agents", 0)]
    ));
    assert_eq!(focused["info"]["title"], "CMA Agent Manager API");
    assert_eq!(focused["servers"][0]["url"], "/");
    assert_eq!(focused["paths"], json!({"/agents": {"get": retained}}));
    assert_eq!(
        focused["tags"],
        json!([{"name": "agents", "description": "Agent resources"}])
    );
    assert_eq!(
        focused["components"],
        json!({"schemas": {
            "Agent": {"properties": {"owner": {"$ref": "#/components/schemas/Owner"}}},
            "Owner": {"type": "string"}
        }})
    );
}

#[test]
fn authorization_helpers_preserve_projection_rules() {
    use cma_api_rest::{
        guild_share_person_allowed, live_event_allowed, owner_session_authority,
        profile_reader_allowed, profile_revision_visible, rest::desktop_origin_permitted,
    };

    assert!(live_event_allowed(false, false));
    assert!(live_event_allowed(true, true));
    assert!(!live_event_allowed(true, false));

    let origins = ["https://cma.example".to_owned()];
    let mut headers = HeaderMap::new();
    assert!(desktop_origin_permitted(&headers, &origins));
    headers.insert(header::COOKIE, HeaderValue::from_static("fixture=value"));
    assert!(!desktop_origin_permitted(&headers, &origins));
    headers.insert(
        header::ORIGIN,
        HeaderValue::from_static("https://other.example"),
    );
    assert!(!desktop_origin_permitted(&headers, &origins));
    headers.insert(
        header::ORIGIN,
        HeaderValue::from_static("https://cma.example"),
    );
    assert!(desktop_origin_permitted(&headers, &origins));
    headers.append(
        header::ORIGIN,
        HeaderValue::from_static("https://cma.example"),
    );
    assert!(!desktop_origin_permitted(&headers, &origins));

    assert!(profile_reader_allowed(true, false));
    assert!(profile_reader_allowed(false, true));
    assert!(!profile_reader_allowed(false, false));
    assert!(profile_revision_visible(true, false, false, true));
    assert!(profile_revision_visible(false, true, true, false));
    assert!(!profile_revision_visible(false, true, true, true));
    assert!(!profile_revision_visible(false, true, false, false));

    assert_eq!(owner_session_authority(false, Some("owner")), Some("owner"));
    assert_eq!(owner_session_authority(true, Some("owner")), None);
    assert_eq!(owner_session_authority::<&str>(false, None), None);
    assert!(guild_share_person_allowed(true, false, true, false));
    assert!(guild_share_person_allowed(true, false, false, true));
    assert!(!guild_share_person_allowed(true, true, true, true));
    assert!(!guild_share_person_allowed(true, false, false, false));
    assert!(guild_share_person_allowed(false, false, false, false));
    assert!(!cma_api_rest::guild_subject_allowed(
        Some("owner"),
        false,
        Some("other"),
        None
    ));
    assert!(cma_api_rest::guild_subject_allowed(
        Some("owner"),
        false,
        None,
        Some("owner")
    ));
    assert!(!cma_api_rest::guild_subject_allowed(
        Some("owner"),
        true,
        Some("owner"),
        None
    ));
    assert!(!cma_api_rest::revision_reader_allowed(
        "owner", "other", true, true, true
    ));
    assert!(cma_api_rest::revision_reader_allowed(
        "owner", "owner", false, false, true
    ));
    assert!(!cma_api_rest::desktop_header_allowed(
        1, None, &origins, false
    ));
    assert!(cma_api_rest::desktop_header_allowed(
        1,
        Some("https://cma.example"),
        &origins,
        true
    ));
}

#[test]
fn rest_text_and_body_rules_preserve_parser_limits() {
    use cma_api_rest::{
        read_idempotent_body,
        rest::{creation_outcomes::lower_hex, is_embed_identifier},
    };

    assert!(lower_hex("ab09", 4));
    assert!(!lower_hex("Ab09", 4));
    assert!(!lower_hex("ab09", 5));
    assert!(!lower_hex("ab0g", 4));

    assert!(read_idempotent_body(true, false));
    assert!(read_idempotent_body(false, true));
    assert!(!read_idempotent_body(false, false));

    assert!(is_embed_identifier("A9-_"));
    assert!(is_embed_identifier(&"a".repeat(128)));
    assert!(!is_embed_identifier(""));
    assert!(!is_embed_identifier(&"a".repeat(129)));
    assert!(!is_embed_identifier("a/b"));
    assert!(!is_embed_identifier("référence"));
}

#[test]
fn activity_request_plan_preserves_refusal_order_and_public_fields() {
    use cma_api_rest::{
        request_activity_plan, OutcomeCodeEdit, RequestActivity, RequestActivityPlan,
    };

    let request = RequestActivity {
        actor: Some("owner"),
        expected_actor: Some("owner"),
        method: Some("PATCH"),
        route: Some(b"/api/v1/resources/{id}"),
        channel: Some("service"),
        status: Some(599),
        outcome_code: Some("internal_domain_refusal"),
        unconfirmed_code: "outcome_unconfirmed",
    };
    assert_eq!(
        request_activity_plan(RequestActivity {
            expected_actor: Some("different"),
            method: None,
            ..request
        }),
        RequestActivityPlan::RefuseActor
    );
    assert_eq!(
        request_activity_plan(RequestActivity {
            method: Some("OPTIONS"),
            ..request
        }),
        RequestActivityPlan::ScrubAndRefuseMethod
    );
    assert_eq!(
        request_activity_plan(RequestActivity { ..request }),
        RequestActivityPlan::ScrubAndPublish {
            keep_route: true,
            keep_channel: true,
            status: Some(599),
            outcome: OutcomeCodeEdit::Status(599),
        }
    );
    assert_eq!(
        request_activity_plan(RequestActivity {
            route: Some(b"/api/v1/resources?id=secret"),
            channel: Some("other"),
            status: Some(600),
            ..request
        }),
        RequestActivityPlan::ScrubAndPublish {
            keep_route: false,
            keep_channel: false,
            status: None,
            outcome: OutcomeCodeEdit::Unconfirmed,
        }
    );
    assert_eq!(
        request_activity_plan(RequestActivity {
            status: Some(100),
            outcome_code: Some("outcome_unconfirmed"),
            ..request
        }),
        RequestActivityPlan::ScrubAndPublish {
            keep_route: true,
            keep_channel: true,
            status: Some(100),
            outcome: OutcomeCodeEdit::Keep,
        }
    );
    let mut route = Some("private route");
    let mut channel = Some("unreviewed channel");
    let mut status = Some(600);
    cma_api_rest::publish_activity_fields(
        &mut route,
        &mut channel,
        &mut status,
        Some("unknown"),
        false,
        false,
        None,
    );
    assert_eq!((route, channel, status), (Some("unknown"), None, None));
    cma_api_rest::publish_activity_fields(
        &mut route,
        &mut channel,
        &mut status,
        None,
        true,
        true,
        Some(204),
    );
    assert_eq!((route, channel, status), (Some("unknown"), None, Some(204)));
    for (expected_actor, method, should_scrub) in [
        ("other", Some("GET"), false),
        ("owner", None, true),
        ("owner", Some("PATCH"), true),
    ] {
        let mut context = Some("target");
        let mut request_id = Some("request");
        let mut actor_scope = Some("scope");
        let mut credential_kind = Some("credential");
        let plan = cma_api_rest::scrub_request_activity(
            RequestActivity {
                expected_actor: Some(expected_actor),
                method,
                ..request
            },
            &mut context,
            &mut request_id,
            &mut actor_scope,
            &mut credential_kind,
        );
        assert_eq!(plan == RequestActivityPlan::RefuseActor, !should_scrub);
        assert_eq!(context, (!should_scrub).then_some("target"));
        assert_eq!(request_id, (!should_scrub).then_some("request"));
        assert_eq!(actor_scope, (!should_scrub).then_some("scope"));
        assert_eq!(credential_kind, (!should_scrub).then_some("credential"));
    }
}

#[tokio::test]
async fn attachment_ticket_is_consumed_on_resource_refusal() {
    use cma_api_rest::{ticket_redeemable, AttachmentClaim, AttachmentTickets};
    use layer2_core::{Authorization, Caller, SubjectId};

    let caller = Caller::new(SubjectId::new("owner"), Authorization::none());
    let tickets = AttachmentTickets::in_memory();
    let wrong_resource = tickets
        .issue(&caller, "sandbox-A", AttachmentClaim::Exclusive)
        .await
        .unwrap();
    assert!(tickets
        .redeem(&wrong_resource.value, "sandbox-a")
        .await
        .unwrap()
        .is_none());
    assert!(tickets
        .redeem(&wrong_resource.value, "sandbox-A")
        .await
        .unwrap()
        .is_none());

    let right_resource = tickets
        .issue(&caller, "sandbox-A", AttachmentClaim::Takeover)
        .await
        .unwrap();
    let redeemed = tickets
        .redeem(&right_resource.value, "sandbox-A")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(redeemed.caller.subject.as_str(), "owner");
    assert_eq!(redeemed.claim, AttachmentClaim::Takeover);
    assert!(tickets
        .redeem(&right_resource.value, "sandbox-A")
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        cma_api_rest::ticket_payload(true, "sandbox-A", "sandbox-A", "owner", 7, "claim"),
        Some(("owner", 7, "claim"))
    );
    assert_eq!(
        cma_api_rest::ticket_payload(false, "sandbox-A", "sandbox-A", "owner", 7, "claim"),
        None
    );
    assert_eq!(
        cma_api_rest::ticket_payload(true, "sandbox-A", "sandbox-B", "owner", 7, "claim"),
        None
    );
    assert!(!ticket_redeemable(false, "sandbox-A", "sandbox-A"));
}

#[tokio::test]
async fn attachment_ticket_store_outcomes_preserve_custody_and_expiry() {
    use cma_api_rest::{
        redeem_taken_attachment_ticket, AttachmentClaim, AttachmentTickets, StoredTicket,
        TakenAttachmentTicket, TicketId, TicketStore,
    };
    use layer2_core::{Authorization, StoreError, SubjectId};
    use std::{sync::Arc, time::SystemTime};
    use tokio::sync::Mutex;

    struct ScriptedTake(Mutex<Option<Result<Option<StoredTicket>, StoreError>>>);

    #[async_trait::async_trait]
    impl TicketStore for ScriptedTake {
        async fn put(&self, _: StoredTicket) -> Result<(), StoreError> {
            panic!("redemption must not write a ticket")
        }

        async fn take(&self, _: &TicketId) -> Result<Option<StoredTicket>, StoreError> {
            self.0.lock().await.take().unwrap_or(Ok(None))
        }
    }

    let error = StoreError::Unavailable("fixture".into());
    let refused =
        AttachmentTickets::new(Arc::new(ScriptedTake(Mutex::new(Some(Err(error.clone()))))));
    assert_eq!(
        refused.redeem("opaque", "sandbox-a").await.err(),
        Some(error)
    );
    assert!(refused
        .redeem("opaque", "sandbox-a")
        .await
        .unwrap()
        .is_none());

    let expired = StoredTicket {
        id: TicketId::from_bytes([0; 32]),
        resource: "sandbox-a".into(),
        subject: SubjectId::new("owner"),
        authorization: Authorization::none(),
        claim: AttachmentClaim::Takeover,
        expires_at: SystemTime::UNIX_EPOCH,
    };
    let store = Arc::new(ScriptedTake(Mutex::new(Some(Ok(Some(expired))))));
    let tickets = AttachmentTickets::new(store.clone());
    assert!(tickets
        .redeem("opaque", "sandbox-a")
        .await
        .unwrap()
        .is_none());
    assert!(store.0.lock().await.is_none());
    assert!(tickets
        .redeem("opaque", "sandbox-a")
        .await
        .unwrap()
        .is_none());

    for (remaining_ns, expected) in [(None, None), (Some(0), None), (Some(1), Some((2, 3, 4)))] {
        let taken = TakenAttachmentTicket {
            remaining_ns,
            resource: "sandbox-a".into(),
            payload: (2, 3, 4),
        };
        assert_eq!(
            redeem_taken_attachment_ticket::<_, _, _, ()>(Ok(Some(taken)), "sandbox-a"),
            Ok(expected)
        );
    }
}

#[test]
fn upload_charge_keeps_the_floor_exact_rounding_and_full_body_bound() {
    use cma_api_rest::transfer_charge::transfer_units;

    for (length, units) in [
        (None, 200),
        (Some(0), 4),
        (Some(20), 4),
        (Some(21), 5),
        (Some(500), 100),
        (Some(501), 101),
        (Some(1_001), 200),
    ] {
        assert_eq!(transfer_units(length, 1_000), units);
    }
}

#[test]
fn trigger_entry_intent_retains_consent_time_and_cookie_attributes() {
    use cma_api_rest::{entry_cookie_attributes, entry_intent_fresh, issue_entry_intent};

    use cma_api_rest::entry_ids;
    assert!(cma_api_rest::public_trigger_id(b"pub_"));
    assert!(!cma_api_rest::public_trigger_id(b"plc_"));
    assert!(!cma_api_rest::public_trigger_id(b"pub_../"));
    assert!(entry_ids(b"pub_a", b"plc_b"));
    assert!(entry_ids(b"pub_", b"plc_"));
    assert!(!entry_ids(b"plc_a", b"pub_b"));
    assert!(!entry_ids(b"pub_a", b"plc_bad/"));
    assert!(!entry_ids(b"pub_a", b"plc"));
    use cma_api_rest::{entry_navigation, entry_origin, single_header};
    assert!(single_header(Some(b"navigate"), false, b"navigate"));
    assert!(!single_header(Some(b"Navigate"), false, b"navigate"));
    assert!(!single_header(Some(b"navigate"), true, b"navigate"));
    assert!(!single_header(None, false, b"navigate"));
    assert!(entry_navigation(true, true, false, false));
    assert!(!entry_navigation(true, true, true, false));
    assert!(!entry_navigation(true, true, false, true));
    assert!(entry_origin(true, None));
    assert!(entry_origin(true, Some(b"same-origin")));
    assert!(!entry_origin(false, Some(b"same-origin")));
    assert!(!entry_origin(true, Some(b"same-site")));
    use cma_api_rest::entry_cookie_value;
    assert_eq!(
        entry_cookie_value(b"400.plc_a"),
        Some((b"400".as_slice(), b"plc_a".as_slice()))
    );
    assert_eq!(
        entry_cookie_value(b"400.plc_a.extra"),
        Some((b"400".as_slice(), b"plc_a.extra".as_slice()))
    );
    assert_eq!(
        entry_cookie_value(b"."),
        Some((b"".as_slice(), b"".as_slice()))
    );
    assert_eq!(entry_cookie_value(b"400"), None);
    use cma_api_rest::parse_entry_timestamp;
    for (text, expected) in [
        ("0", Some(0)),
        ("+00000000000000000000400", Some(400)),
        ("18446744073709551615", Some(u64::MAX)),
        ("18446744073709551616", None),
        ("", None),
        ("+", None),
        ("-0", None),
        (" 400", None),
        ("400 ", None),
        ("٤٠٠", None),
    ] {
        assert_eq!(parse_entry_timestamp(text.as_bytes()), expected, "{text:?}");
        assert_eq!(text.parse::<u64>().ok(), expected, "{text:?}");
    }
    assert_eq!(parse_entry_timestamp(b"\xff"), None);
    use cma_api_rest::entry_cookie_placement;
    assert_eq!(
        entry_cookie_placement(b"pub_a", b"+000400", b"plc_a", 1_000),
        Some(b"plc_a".as_slice())
    );
    assert_eq!(
        entry_cookie_placement(b"pub_a", b"399", b"plc_a", 1_000),
        None
    );
    assert_eq!(
        entry_cookie_placement(b"pub_a", b"1001", b"plc_a", 1_000),
        None
    );
    assert_eq!(
        entry_cookie_placement(b"pub_a", b"400", b"pub_a", 1_000),
        None
    );
    assert_eq!(
        entry_cookie_placement(b"pub_a", b"400", b"plc_\xff", 1_000),
        None
    );
    assert_eq!(
        entry_cookie_placement(b"pub_a", b"400x", b"plc_a", 1_000),
        None
    );
    use cma_api_rest::{first_named_entry_cookie, named_entry_cookie_member};
    assert_eq!(
        named_entry_cookie_member(b" k=v=a \t", b"k"),
        Some(b"v=a".as_slice())
    );
    assert_eq!(named_entry_cookie_member(b"k =v", b"k"), None);
    for (field, name, expected) in [
        (
            b" \tk=v=a\t; k=second".as_slice(),
            b"k".as_slice(),
            Some(b"v=a".as_slice()),
        ),
        (b"k=no; kk=yes", b"kk", Some(b"yes")),
        (b"k =value", b"k", None),
        (b"k=  value  ", b"k", Some(b"  value")),
        (b"k=;k=fresh", b"k", Some(b"")),
        (b"invalid; other=before; k=after", b"k", Some(b"after")),
        (b"k=x", b"k=", None),
    ] {
        assert_eq!(first_named_entry_cookie(field, name), expected);
    }
    assert!(issue_entry_intent(true, false));
    assert!(!issue_entry_intent(true, true));
    assert!(!issue_entry_intent(false, false));
    assert!(entry_intent_fresh(1_000, 400));
    assert!(!entry_intent_fresh(1_000, 399));
    assert!(!entry_intent_fresh(1_000, 1_001));
    assert_eq!(
        entry_cookie_attributes(true, true),
        ("__Host-", "; Secure", 600)
    );
    assert_eq!(
        entry_cookie_attributes(true, false),
        ("__Host-", "; Secure", 0)
    );
    assert_eq!(entry_cookie_attributes(false, true), ("", "", 600));
}

#[test]
fn request_custody_keeps_refusal_precedence_and_store_results() {
    use cma_api_rest::{
        creation_binding_valid, transcript_continuation, verify_launch_subject,
        worker_digest_request, worker_lookup_answer, ExpectedSubjectError, WorkerRequestError,
    };

    use cma_api_rest::subject_header;
    assert_eq!(subject_header(b"v1.YQ", false), Some(b"YQ".as_slice()));
    assert_eq!(subject_header(b"v1.YQ", true), None);
    assert_eq!(subject_header(b"v2.YQ", false), None);
    assert_eq!(subject_header(b"v1", false), None);
    let mut field = b"v1.".to_vec();
    field.resize(4096, b'a');
    assert_eq!(subject_header(&field, false), Some(&field[3..]));
    field.push(b'a');
    assert_eq!(subject_header(&field, false), None);
    assert!(transcript_continuation(
        "a",
        None,
        (None, None, None),
        Some(20)
    ));
    assert!(transcript_continuation(
        "a",
        Some("a"),
        (Some(1), Some(0), Some(5)),
        Some(20)
    ));
    assert!(!transcript_continuation(
        "a",
        Some("b"),
        (Some(1), Some(0), Some(5)),
        Some(20)
    ));
    assert!(!transcript_continuation(
        "a",
        Some("a"),
        (Some(1), Some(0), Some(5)),
        None
    ));
    assert!(!transcript_continuation(
        "a",
        Some("a"),
        (Some(1), None, Some(5)),
        Some(20)
    ));
    assert_eq!(verify_launch_subject("a", "a", true), Ok(()));
    assert_eq!(
        verify_launch_subject("b", "a", true),
        Err(ExpectedSubjectError::Mismatch)
    );
    assert_eq!(
        verify_launch_subject("b", "a", false),
        Err(ExpectedSubjectError::Invalid)
    );
    assert_eq!(
        verify_launch_subject("", "a", true),
        Err(ExpectedSubjectError::Invalid)
    );
    assert!(creation_binding_valid(true, "expected", "expected"));
    assert!(!creation_binding_valid(true, "wrong", "expected"));
    assert!(!creation_binding_valid(false, "expected", "expected"));
    let digest = [b'f'; 64];
    assert_eq!(
        worker_digest_request(true, Some(&digest)),
        Ok(digest.as_slice())
    );
    assert_eq!(
        worker_digest_request(true, Some(b"invalid")),
        Err(WorkerRequestError::InvalidDigest)
    );
    assert_eq!(
        worker_digest_request(false, Some(b"invalid")),
        Err(WorkerRequestError::AuthenticationRequired)
    );
    assert_eq!(worker_lookup_answer::<(), ()>(Ok(Ok(true))), Some(true));
    assert_eq!(worker_lookup_answer::<(), ()>(Ok(Ok(false))), Some(false));
    assert_eq!(worker_lookup_answer::<(), ()>(Ok(Err(()))), None);
    assert_eq!(worker_lookup_answer::<(), ()>(Err(())), None);
    assert_eq!(
        cma_api_rest::launch_subject_problem(ExpectedSubjectError::Invalid),
        (
            400,
            "command-subject-condition-invalid",
            "A single canonical expected command account is required.",
            "command_subject_condition_invalid",
        )
    );
    assert_eq!(cma_api_rest::launch_subject_problem(ExpectedSubjectError::Mismatch), (
        409, "command-subject-mismatch", "Sign in with the same CMA account that made this request. The original request remains unresolved.", "command_subject_mismatch",
    ));
    use cma_api_rest::{worker_answer, worker_refusal, WorkerAnswer};
    assert_eq!(
        worker_answer::<(), ()>(Ok(Ok(true))),
        WorkerAnswer::KnownWorker
    );
    assert_eq!(
        worker_answer::<(), ()>(Ok(Ok(false))),
        WorkerAnswer::Unknown
    );
    for failed in [Ok(Err(())), Err(())] {
        assert_eq!(
            worker_answer(failed),
            WorkerAnswer::Refused {
                status: 503,
                code: "worker_classifier_unavailable",
                detail: "Worker credential classification is temporarily unavailable.",
            }
        );
    }
    assert_eq!(
        worker_refusal(WorkerRequestError::AuthenticationRequired),
        (
            401,
            "worker_classifier_auth_required",
            "Gateway machine service authentication is required.",
        )
    );
    assert_eq!(
        worker_refusal(WorkerRequestError::InvalidDigest),
        (
            400,
            "worker_classifier_invalid_digest",
            "Supply exactly one lowercase 64-character SHA-256 digest.",
        )
    );
}

#[test]
fn covered_creation_keys_require_exact_parts_and_canonical_days() {
    use cma_api_rest::{
        creation_key::{parse_creation_day, parse_creation_key},
        rest::creation_outcomes::is_covered_key,
    };

    let epoch = "a".repeat(32);
    let nonce = "b".repeat(32);
    let binding = "c".repeat(64);
    let key = |day: &str| format!("cma1.{epoch}.{day}.{nonce}.{binding}");
    for (day, expected) in [("0", 0), ("1", 1), ("4294967295", 4_294_967_295)] {
        let input = key(day);
        assert!(is_covered_key(&input));
        assert_eq!(parse_creation_day(day.as_bytes()), Some(expected));
        let fields = parse_creation_key(input.as_bytes()).unwrap();
        assert_eq!(fields.epoch, epoch.as_bytes());
        assert_eq!(fields.day, day.as_bytes());
        assert_eq!(fields.day_number, expected);
        assert_eq!(fields.nonce, nonce.as_bytes());
        assert_eq!(fields.binding, binding.as_bytes());
    }
    for invalid in ["", "00", "01", "+1", "1 ", "4294967296", "99999999999"] {
        assert!(!is_covered_key(&key(invalid)));
        assert_eq!(parse_creation_day(invalid.as_bytes()), None);
    }
    assert!(!is_covered_key(&format!("{}.", key("1"))));
    assert!(!is_covered_key(
        &key("1").replace(&nonce, &nonce.to_uppercase())
    ));
}

#[test]
fn creation_lookup_refuses_invalid_shape_before_wrong_deployment() {
    use cma_api_rest::rest::creation_outcomes::{
        Algorithm, IdentityError, LookupRequest, Operation, RequestFingerprint,
    };
    use layer2_core::SubjectId;

    let deployment = "a".repeat(64);
    let elsewhere = "b".repeat(64);
    let owner = SubjectId::new("owner");
    let mut lookup = LookupRequest {
        version: 1,
        deployment: deployment.clone(),
        method: "POST".into(),
        path: "/api/v1/sandboxes".into(),
        idempotency_key: "ordinary-operation".into(),
        fingerprint: RequestFingerprint {
            algorithm: Algorithm::NyxidWire,
            digest: "c".repeat(64),
        },
        claim_id: Some("d".repeat(32)),
        operation_id: None,
    };
    let identity = {
        let expected = deployment.clone();
        lookup.identity(&owner, &expected).unwrap()
    };
    assert_eq!(identity.operation, Operation::Sandbox);
    assert_eq!(identity.owner.as_str(), "owner");
    assert_eq!(identity.key, "ordinary-operation");
    assert_eq!(identity.deployment, deployment);
    assert_eq!(identity.algorithm, Algorithm::NyxidWire);
    assert_eq!(identity.wire_digest, "c".repeat(64));
    assert!(identity.period().unwrap().is_none());
    let key = format!(
        "cma1.{}.20000.{}.b1d6fe598fa05bc4c09ced190765f504195211e00ab53d2ee12d459c4bd44c18",
        "1".repeat(32),
        "2".repeat(32)
    );
    let binding_owner = SubjectId::new("owner-甲");
    let binding = cma_api_rest::rest::creation_outcomes::Identity {
        owner: &binding_owner,
        key: &key,
        wire_digest: "c0486b7300c06afb4a72e04fdfe88855df403d3bac3cdb6e8bc93fe17f7f4af5",
        ..identity
    };
    let period = binding.period().unwrap().unwrap();
    assert_eq!(period.epoch, "1".repeat(32));
    assert_eq!(period.day, 20000);
    let alternate = cma_api_rest::rest::creation_outcomes::Identity {
        algorithm: Algorithm::Sha256Wire,
        ..binding
    };
    assert!(matches!(alternate.period(), Err(IdentityError::Mismatch)));
    assert!(matches!(
        lookup.identity(&owner, &elsewhere),
        Err(IdentityError::Mismatch)
    ));
    lookup.operation_id = Some("e".repeat(32));
    assert!(matches!(
        lookup.identity(&owner, &elsewhere),
        Err(IdentityError::Invalid)
    ));
    lookup.path = "/api/v1/agents".into();
    lookup.claim_id = None;
    assert_eq!(
        lookup.identity(&owner, &deployment).unwrap().operation,
        Operation::AgentBootstrap
    );
    for key in ["!".into(), "~".repeat(255)] {
        lookup.idempotency_key = key;
        let identity = lookup.identity(&owner, &deployment).unwrap();
        assert_eq!(identity.key, lookup.idempotency_key);
        assert_eq!(identity.operation, Operation::AgentBootstrap);
        assert!(matches!(
            lookup.identity(&owner, &elsewhere),
            Err(IdentityError::Mismatch)
        ));
    }
    for key in [
        "".into(),
        " ".into(),
        "\x7f".into(),
        "é".into(),
        "~".repeat(256),
    ] {
        lookup.idempotency_key = key;
        for expected in [&deployment, &elsewhere] {
            assert!(
                matches!(
                    lookup.identity(&owner, expected),
                    Err(IdentityError::Invalid)
                ),
                "key={:?}",
                lookup.idempotency_key
            );
        }
    }
}

#[test]
fn canonical_request_id_preserves_exact_uuid_spelling() {
    use cma_api_rest::rest::normalize_request_id;

    assert_eq!(
        normalize_request_id("  01234567-89ab-cdef-0000-0123456789ab\t"),
        Some("01234567-89ab-cdef-0000-0123456789ab")
    );
    let id = "01234567-89ab-cdef-0000-0123456789ab";
    for whitespace in [" ", "\t", "\r", "\n", "\x0c"] {
        let padded = format!("{whitespace}{id}{whitespace}");
        assert_eq!(normalize_request_id(&padded), Some(id));
    }
    for whitespace in ["\x0b", "\u{a0}"] {
        let padded = format!("{whitespace}{id}");
        assert_eq!(normalize_request_id(&padded), None);
    }
    for invalid in [
        "01234567-89AB-cdef-0000-0123456789ab",
        "0123456789abcdef00000123456789ab",
        "01234567_89ab-cdef-0000-0123456789ab",
        "{01234567-89ab-cdef-0000-0123456789ab}",
        "01234567-89ab-cdef-0000-0123456789ag",
    ] {
        assert_eq!(normalize_request_id(invalid), None);
    }
}

#[test]
fn model_lineage_rejects_changed_owner_and_credentials() {
    use cma_api_rest::model_lineage::{same_model_lineage, ModelLineage};

    use cma_api_rest::model_lineage::{model_availability, ModelAvailability};
    assert_eq!(
        model_availability(true, false, true, true, false),
        ModelAvailability::Hidden
    );
    assert_eq!(
        model_availability(false, true, true, true, false),
        ModelAvailability::Hidden
    );
    assert_eq!(
        model_availability(false, false, true, true, true),
        ModelAvailability::ReadOnly
    );
    assert_eq!(
        model_availability(false, false, true, true, false),
        ModelAvailability::Probe
    );
    let before = ModelLineage {
        agent: "agt_old",
        agent_created: "agent-incarnation",
        worktree: "wt_active",
        creation_worktree: "wt_original",
        workspace: "ws_active",
        workspace_created: "workspace-incarnation",
        sandbox: "sbx_active",
        sandbox_created: "sandbox-incarnation",
        owner: "subject-a",
    };
    assert!(same_model_lineage(before, before, true));
    assert!(!same_model_lineage(before, before, false));
    assert!(!same_model_lineage(
        before,
        ModelLineage {
            owner: "subject-b",
            ..before
        },
        true
    ));
    assert!(!same_model_lineage(
        before,
        ModelLineage {
            creation_worktree: "wt_other",
            ..before
        },
        true,
    ));
}

#[test]
fn idempotency_replay_does_not_reexecute_fenced_operations() {
    use cma_api_rest::reservation::stored_reservation_action;
    use cma_api_rest::reservation::{reservation_action, Reservation, ReservationAction};
    use layer2_core::OperationReservation;

    assert!(matches!(
        stored_reservation_action(OperationReservation::Acquired),
        ReservationAction::Execute
    ));
    assert!(matches!(
        stored_reservation_action(OperationReservation::Pending),
        ReservationAction::Fenced(IdempotencyProblem::Pending)
    ));
    assert!(matches!(
        stored_reservation_action(OperationReservation::RecoveryRequired),
        ReservationAction::Fenced(IdempotencyProblem::RecoveryRequired)
    ));
    assert!(matches!(
        stored_reservation_action(OperationReservation::FingerprintMismatch),
        ReservationAction::Refuse(IdempotencyProblem::Reused)
    ));
    assert!(
        matches!(stored_reservation_action(OperationReservation::Complete(vec![0, 1, 255])), ReservationAction::Replay(bytes) if bytes == [0, 1, 255])
    );

    assert!(matches!(
        reservation_action(Reservation::<Vec<u8>>::Acquired),
        ReservationAction::Execute
    ));
    assert!(matches!(
        reservation_action(Reservation::<Vec<u8>>::Pending),
        ReservationAction::Fenced(IdempotencyProblem::Pending)
    ));
    assert!(matches!(
        reservation_action(Reservation::<Vec<u8>>::RecoveryRequired),
        ReservationAction::Fenced(IdempotencyProblem::RecoveryRequired)
    ));
    assert!(matches!(
        reservation_action(Reservation::<Vec<u8>>::FingerprintMismatch),
        ReservationAction::Refuse(IdempotencyProblem::Reused)
    ));
    assert!(
        matches!(reservation_action(Reservation::Complete(vec![0, 1, 255])),
        ReservationAction::Replay(bytes) if bytes == [0, 1, 255])
    );
}

#[test]
fn runtime_update_followup_takes_priority_over_pending_failure() {
    use cma_api_rest::runtime_update::{retry_guidance, update_notice, UpdateNotice};
    use cma_api_rest::runtime_update::{runtime_update_decision, RuntimeUpdateFacts, UpdateState};
    let notice = UpdateNotice {
        followup: true,
        user_selected: true,
        unknown_origin: false,
        machine: false,
        same_home: true,
        can_update: false,
        requires_grant: false,
        pending: true,
        failed: true,
        reviving: true,
        queued: true,
        confirmed: true,
        machine_blocked: false,
        qualified: true,
        status_reason: Some("blocked"),
    };
    assert_eq!(
        update_notice(notice),
        Some("Resuming the retained runtime on its original image before updating.")
    );
    assert_eq!(
        update_notice(UpdateNotice {
            followup: false,
            ..notice
        }),
        Some("Managed runtime updates require a managed Sandbox image.")
    );
    assert_eq!(
        update_notice(UpdateNotice {
            followup: false,
            user_selected: false,
            ..notice
        }),
        None
    );
    assert_eq!(
        retry_guidance(true, false, true),
        "Retry the runtime update after reviewing the target image."
    );
    assert_eq!(retry_guidance(false, true, true), "Retry is currently unavailable. Check the Sandbox status again after the current work finishes.");
    let facts = RuntimeUpdateFacts {
        followup: true,
        reviving: true,
        pending: true,
        started: true,
        failed: true,
        same_home: true,
        qualified: true,
        confirmed: true,
        current_version: Some("old"),
        latest_version: "new",
        service_allows_update: true,
    };
    let followup = runtime_update_decision(facts);
    assert_eq!(followup.state, UpdateState::Queued);
    assert!(!followup.can_update);
    assert!(followup.update_available);
    let failed = runtime_update_decision(RuntimeUpdateFacts {
        followup: false,
        ..facts
    });
    assert_eq!(failed.state, UpdateState::Failed);
    let updating = runtime_update_decision(RuntimeUpdateFacts {
        followup: false,
        failed: false,
        reviving: false,
        ..facts
    });
    assert_eq!(updating.state, UpdateState::Updating);
    let available = runtime_update_decision(RuntimeUpdateFacts {
        followup: false,
        pending: false,
        ..facts
    });
    assert_eq!(available.state, UpdateState::Available);
    let no_home = runtime_update_decision(RuntimeUpdateFacts {
        same_home: false,
        followup: false,
        pending: false,
        ..facts
    });
    assert_eq!(no_home.state, UpdateState::UpToDate);
    assert!(!no_home.update_available);
}

#[test]
fn capacity_split_preserves_admission_limits() {
    use cma_api_rest::{capacity_split, unpooled_reserve};

    assert_eq!(capacity_split(0, 0), Some((0, 0)));
    assert_eq!(capacity_split(50, 1), Some((49, 1)));
    assert_eq!(capacity_split(50, 8), Some((42, 8)));
    assert_eq!(capacity_split(16, 16), Some((0, 16)));
    assert_eq!(capacity_split(16, 17), None);
    assert_eq!(capacity_split(usize::MAX, 0), Some((usize::MAX, 0)));
    assert_eq!(unpooled_reserve(8, 7), None);
    assert_eq!(unpooled_reserve(8, 8), None);
    assert_eq!(unpooled_reserve(1, 8), Some(8));
}

#[path = "boundary/owner_redemption.rs"]
mod owner_redemption;

#[tokio::test]
async fn runtime_canary_refusals_preserve_public_problems() {
    use cma_api_rest::rest::runtime_canary::CanaryRefusal;

    for (refusal, status, slug, code, detail) in [
        (
            CanaryRefusal::Forbidden,
            403,
            "runtime-canary-forbidden",
            "runtime_canary_forbidden",
            "Runtime canary authority is unavailable to this caller.",
        ),
        (
            CanaryRefusal::Invalid,
            422,
            "runtime-canary-invalid",
            "runtime_canary_invalid",
            "The runtime canary request is invalid.",
        ),
        (
            CanaryRefusal::Closed,
            409,
            "runtime-canary-closed",
            "runtime_canary_closed",
            "Fresh runtime canary admission is closed.",
        ),
        (
            CanaryRefusal::Conflict,
            409,
            "runtime-canary-conflict",
            "runtime_canary_conflict",
            "The request differs from the current runtime canary authority.",
        ),
        (
            CanaryRefusal::Unavailable,
            503,
            "runtime-canary-unavailable",
            "runtime_canary_unavailable",
            "Runtime canary persistence is unresolved. Retry this request with its original key.",
        ),
    ] {
        let response = refusal.into_response();
        assert_eq!(response.status().as_u16(), status);
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "application/problem+json"
        );
        let body = to_bytes(response.into_body(), 4096).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
            json!({
                "type": format!("https://spec.chrono-ai.fun/cma/1.0/problems/{slug}"),
                "title": slug.replace('-', " "),
                "status": status,
                "detail": detail,
                "code": code,
            }),
        );
    }
}

#[tokio::test]
async fn account_reads_apply_binding_veto_and_owner_evidence_precedence() {
    use std::sync::Arc;

    use axum::body::Body;
    use cma_api_rest::{
        rest::{
            account_deletion_router,
            account_quota::{
                self, AccountQuota, AccountQuotaReader, DailyModelBudget, RequestRates,
            },
        },
        AuthMethod, AuthenticatedSubject,
    };
    use cma_types::{Caller, SubjectId};
    use layer2_core::account_deletion::{
        AccountDeletionService, AccountReadAuthority, AvailableAccounts,
        MemoryAccountDeletionStore, OwnerSessionAuthority,
    };
    use tower::ServiceExt;

    struct Reader;
    #[async_trait::async_trait]
    impl AccountQuotaReader for Reader {
        async fn read(&self, caller: &Caller) -> AccountQuota {
            assert_eq!(caller.subject.as_str(), "account-owner");
            AccountQuota {
                sandboxes: None,
                daily_model_budget: DailyModelBudget::Inactive,
                request_rates: RequestRates {
                    default_per_minute: 41,
                    create_per_minute: 19,
                    input_per_minute: 23,
                    response_input_tier: false,
                },
            }
        }
    }

    let quota = account_quota::router(Arc::new(Reader));
    let deletion = account_deletion_router(Arc::new(AccountDeletionService::new(
        Arc::new(MemoryAccountDeletionStore::default()),
        Arc::new(AvailableAccounts),
        true,
    )));
    let owner = Some("account-owner");
    let other = Some("other-owner");
    for (session, read_key, binding, expected) in [
        (None, None, false, false),
        (None, owner, false, true),
        (None, other, false, false),
        (owner, other, false, true),
        (other, owner, false, false),
        (owner, owner, true, false),
        (None, owner, true, false),
    ] {
        for (router, path, success, accepted_code, refused_code) in [
            (
                &quota,
                "/api/v1/account/quota",
                StatusCode::OK,
                None,
                "account_quota_requires_owner_session",
            ),
            (
                &deletion,
                "/api/v1/account/deletion",
                StatusCode::NOT_FOUND,
                Some("account_deletion_not_found"),
                "account_deletion_requires_owner_session",
            ),
        ] {
            let mut request =
                Request::get(path).extension(AuthenticatedSubject(SubjectId::new("account-owner")));
            if let Some(session) = session {
                request = request.extension(OwnerSessionAuthority::verified_personal(
                    SubjectId::new(session),
                ));
            }
            if let Some(read_key) = read_key {
                request =
                    request.extension(AccountReadAuthority::verified(SubjectId::new(read_key)));
            }
            if binding {
                request = request.extension(AuthMethod::BindingKey {
                    binding_id: "fixture-binding".into(),
                });
            }
            let response = router
                .clone()
                .oneshot(request.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(
                response.headers()[header::CACHE_CONTROL],
                "private, no-store"
            );
            assert_eq!(
                response.status(),
                if expected {
                    success
                } else {
                    StatusCode::FORBIDDEN
                }
            );
            let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
            let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            match (expected, accepted_code) {
                (true, None) => assert_eq!(body["request_rates"]["default_per_minute"], 41),
                (true, Some(code)) => assert_eq!(body["code"], code),
                (false, _) => assert_eq!(body["code"], refused_code),
            }
        }
    }

    let read_only = Request::post("/api/v1/account/deletion")
        .header(header::CONTENT_TYPE, "application/json")
        .header("idempotency-key", "read-only")
        .extension(AuthenticatedSubject(SubjectId::new("account-owner")))
        .extension(AccountReadAuthority::verified(SubjectId::new(
            "account-owner",
        )))
        .body(Body::from(r#"{"acknowledge":"irreversible"}"#))
        .unwrap();
    let response = deletion.oneshot(read_only).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let body = to_bytes(response.into_body(), 4096).await.unwrap();
    let problem: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(problem["code"], "account_deletion_requires_owner_session");
}

#[tokio::test]
async fn subscription_sign_in_checks_the_exact_nonempty_direct_key() {
    use std::sync::{Arc, Mutex};

    use cma_api_rest::rest::{SubscriptionKeyStore, SubscriptionSignIn};
    use cma_types::SubjectId;
    use layer2_core::sandbox::agent_io::ApprovalOrigin;

    #[derive(Default)]
    struct Keys(Mutex<Vec<(String, String, String)>>);

    #[async_trait::async_trait]
    impl SubscriptionKeyStore for Keys {
        async fn outside_sandboxes(&self, owner: &SubjectId, id: &str, digest: &str) -> bool {
            self.0.lock().unwrap().push((
                owner.as_str().to_owned(),
                id.to_owned(),
                digest.to_owned(),
            ));
            id == "owner-key" && digest == "owner-digest"
        }
    }

    let keys = Arc::new(Keys::default());
    let sign_in = SubscriptionSignIn::new("subscription", keys.clone());
    let owner = SubjectId::new("fixture-owner");
    let key = |id: Option<&str>, sha256: Option<&str>| ApprovalOrigin::AgentKey {
        id: id.map(str::to_owned),
        sha256: sha256.map(str::to_owned),
    };
    assert!(sign_in.permits(&owner, "ordinary").await);
    assert!(!sign_in.permits(&owner, "subscription").await);
    assert!(
        ApprovalOrigin::Person
            .scope(sign_in.permits(&owner, "subscription"))
            .await
    );
    assert!(
        key(None, None)
            .scope(sign_in.permits(&owner, "ordinary"))
            .await
    );
    for origin in [
        key(None, Some("owner-digest")),
        key(Some("owner-key"), None),
        key(Some(""), Some("owner-digest")),
        key(Some("owner-key"), Some("")),
    ] {
        assert!(!origin.scope(sign_in.permits(&owner, "subscription")).await);
    }
    assert!(keys.0.lock().unwrap().is_empty());
    assert!(
        key(Some("owner-key"), Some("owner-digest"))
            .scope(sign_in.permits(&owner, "subscription"))
            .await
    );
    assert!(
        !key(Some("sandbox-key"), Some("owner-digest"))
            .scope(sign_in.permits(&owner, "subscription"))
            .await
    );
    assert_eq!(
        *keys.0.lock().unwrap(),
        vec![
            (
                "fixture-owner".into(),
                "owner-key".into(),
                "owner-digest".into()
            ),
            (
                "fixture-owner".into(),
                "sandbox-key".into(),
                "owner-digest".into()
            ),
        ],
    );
}

#[test]
fn personal_key_route_rules_preserve_port_decisions() {
    use cma_api_rest::{
        guild_management_allowed, management_audit, subscription_attribution,
        subscription_caller_plan, SubscriptionCallerPlan::*,
    };

    let caller = Some("account-owner");
    assert!(guild_management_allowed(
        caller, false, None, None, true, true
    ));
    assert!(!guild_management_allowed(
        caller, true, caller, caller, true, true
    ));
    assert!(!guild_management_allowed(
        caller, false, None, None, true, false
    ));
    assert!(!guild_management_allowed(
        caller, false, None, None, false, true
    ));
    assert!(!guild_management_allowed(
        caller,
        false,
        Some("other"),
        Some("other"),
        false,
        false
    ));
    assert!(guild_management_allowed(
        caller, false, None, caller, false, false
    ));
    assert!(guild_management_allowed(
        None, true, None, None, false, false
    ));

    let plan = |required, person, id, digest| {
        let requested = if required { "subscription" } else { "ordinary" };
        subscription_caller_plan("subscription", requested, person, id, digest)
    };
    assert_eq!(plan(false, false, None, None), Allow);
    assert_eq!(plan(true, true, None, None), Allow);
    assert_eq!(
        plan(true, false, Some("key"), Some("digest")),
        CheckOutside("key", "digest")
    );
    assert_eq!(plan(true, false, Some("key"), Some("")), Refuse);
    assert_eq!(plan(true, false, Some(""), Some("digest")), Refuse);
    assert_eq!(plan(true, false, Some("key"), None), Refuse);

    assert_eq!(
        subscription_attribution(true, true, "launch"),
        Some("launch")
    );
    assert_eq!(subscription_attribution(false, true, "launch"), None);
    assert_eq!(subscription_attribution(true, false, "launch"), None);
    assert_eq!(
        management_audit(false, true, true, true, Some(3)),
        Some(("agent_key", Some(3)))
    );
    assert_eq!(
        management_audit(false, true, true, false, None::<u8>),
        Some(("agent_key", None))
    );
    assert_eq!(
        management_audit(false, true, false, true, Some(3)),
        Some(("signed_person", None))
    );
    assert_eq!(
        management_audit(false, true, false, false, Some(3)),
        Some(("owner", None))
    );
    assert_eq!(management_audit(true, true, true, true, Some(3)), None);
    assert_eq!(management_audit(false, false, true, true, Some(3)), None);
}

#[test]
fn privacy_export_preserves_continuation_and_byte_bound() {
    use cma_api_rest::{export_continuation, export_payload_fits};

    let agent = "agt_fixture";
    let complete = (Some(3), Some(5), Some(9));
    let cursor = |(turn, after, through), limit| {
        export_continuation(agent, turn, after, through, limit)
    };
    assert_eq!(cursor(complete, 1), Some((agent, 3, 5, 9, 1)));
    assert_eq!(cursor(complete, 32), Some((agent, 3, 5, 9, 32)));
    assert_eq!(cursor(complete, 0), None);
    assert_eq!(cursor(complete, 33), None);
    for incomplete in [
        (None, Some(5), Some(9)),
        (Some(3), None, Some(9)),
        (Some(3), Some(5), None),
        (None, None, None),
        (Some(0), Some(5), Some(9)),
        (Some(3), Some(5), Some(5)),
        (Some(3), Some(5), Some(4)),
    ] {
        assert_eq!(cursor(incomplete, 17), None);
    }

    const LIMIT: usize = 1024 * 1024;
    for (used, incoming, expected) in [
        (0, LIMIT, true),
        (LIMIT - 1, 1, true),
        (LIMIT, 0, true),
        (LIMIT, 1, false),
        (LIMIT + 1, 0, false),
        (0, LIMIT + 1, false),
        (usize::MAX, 1, false),
        (1, usize::MAX, false),
    ] {
        assert_eq!(export_payload_fits(used, incoming), expected);
    }
}

#[test]
fn privacy_export_record_labels_preserve_public_meaning() {
    use cma_api_rest::{export_role, export_turn, ExportTurn::*};

    let at = "2026-01-02T03:04:05Z";
    assert_eq!(export_turn(Active), ("active", None, false));
    assert_eq!(export_turn(Completed(at)), ("completed", Some(at), false));
    assert_eq!(export_turn(Interrupted(at)), ("interrupted", Some(at), false));
    assert_eq!(export_turn(Failed(at, "conversation_output_gap")), ("failed", Some(at), true));
    assert_eq!(export_turn(Failed(at, "runtime_failed")), ("failed", Some(at), false));
    assert_eq!(export_role(true), "user");
    assert_eq!(export_role(false), "assistant");
}

#[test]
fn recovery_receipts_require_every_original_request_field() {
    use cma_api_rest::{same_recovery_request, RecoveryRequestIdentity};

    let original = RecoveryRequestIdentity {
        agent_id: "fixture-agent",
        creation_key: "fixture-creation",
        creation_fingerprint: "fixture-fingerprint",
        failure_seq: 7,
        requested_at: "2026-01-01T00:00:00Z",
    };
    assert!(same_recovery_request(original, original));
    for changed in [
        RecoveryRequestIdentity { agent_id: "other-agent", ..original },
        RecoveryRequestIdentity { creation_key: "other-creation", ..original },
        RecoveryRequestIdentity { creation_fingerprint: "other-fingerprint", ..original },
        RecoveryRequestIdentity { failure_seq: 8, ..original },
        RecoveryRequestIdentity { requested_at: "2026-01-01T00:00:01Z", ..original },
    ] {
        assert!(!same_recovery_request(original, changed));
    }
}

#[test]
fn relocated_http_rules_preserve_boundary_values() {
    use cma_api_rest::{
        diagnostic_correlation, http_observation_method, retained_context_route,
        retired_image_edge_probe,
    };

    assert!(retired_image_edge_probe(Some("edge")));
    for query in [None, Some(""), Some("EDGE"), Some("edge="), Some("edge&x=1")] {
        assert!(!retired_image_edge_probe(query));
    }
    for method in ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"] {
        assert_eq!(http_observation_method(method), method);
    }
    for method in ["CONNECT", "TRACE", "", "get"] {
        assert_eq!(http_observation_method(method), "OTHER");
    }

    let route = "/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}/events/{event_id}";
    assert!(retained_context_route("GET", route));
    assert!(!retained_context_route("HEAD", route));
    assert!(!retained_context_route("GET", "/other"));
    let value = b"0123456789abcdef0123456789abcdef";
    assert_eq!(diagnostic_correlation(Some(value), None), Some(value.as_slice()));
    assert_eq!(diagnostic_correlation(Some(value), Some(value)), None);
    assert_eq!(diagnostic_correlation(Some(&value[..31]), None), None);
    assert_eq!(diagnostic_correlation(Some(b"0123456789ABCDEF0123456789ABCDEF"), None), None);
    assert_eq!(diagnostic_correlation(None, None), None);
}

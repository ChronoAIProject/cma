//! Complete one browser-bound attempt without recreating revoked custody.
use super::*;
use crate::login_callback_rules::{
    accept_consumed_attempt, callback_explicit_start, callback_has_silent_state,
    callback_lifetime_seconds, callback_persistence_refusal, callback_provider_failure_code,
    callback_release, callback_target, observe_callback_provider, observe_callback_start,
    plan_callback_cleanup, select_callback_code, select_callback_custody, select_callback_entry,
    select_callback_registration, select_callback_token, select_callback_write, CallbackCode,
    CallbackCustody, CallbackEntry, CallbackPersistenceRefusal, CallbackPersistenceStage,
    CallbackProviderStage, CallbackRegistration, CallbackToken, CallbackWrite, ConsumedAttempt,
    ExplicitStart,
};
use crate::standing_rules::{account_standing_verdict, StandingVerdict};

pub(super) async fn callback(
    State(auth): State<Arc<AuthState>>,
    Query(params): Query<CallbackParams>,
    headers: HeaderMap,
) -> Response {
    callback_for_scope(auth, params, headers, true).await
}

pub(super) async fn account_callback(
    State(auth): State<Arc<AuthState>>,
    Query(params): Query<CallbackParams>,
    headers: HeaderMap,
) -> Response {
    callback_for_scope(auth, params, headers, false).await
}

// Also applies login_callback_rules::select_callback_entry, login_callback_rules::plan_callback_cleanup.
// formal: core — Read the Axum binding cookie and consume the store attempt before applying callback and cleanup decisions. | login_callback_rules::accept_consumed_attempt
async fn callback_for_scope(
    auth: Arc<AuthState>,
    params: CallbackParams,
    headers: HeaderMap,
    actor_links: bool,
) -> Response {
    let state = match select_callback_entry(
        matches!(auth.mode, AuthMode::Provider { .. }),
        params.state.as_deref(),
    ) {
        CallbackEntry::Redirect => return Redirect::to("/").into_response(),
        CallbackEntry::MissingState => {
            return login_failure(StatusCode::BAD_REQUEST, "login_state_missing", None);
        }
        CallbackEntry::ReadBinding(state) => state,
    };
    let cookie_name = binding_cookie_name(state);
    let Some(binding) = request_cookie(&headers, &cookie_name) else {
        return silent::fallback(
            callback_has_silent_state(state.as_bytes()),
            None,
            login_failure(
                StatusCode::BAD_REQUEST,
                "login_browser_binding_missing",
                None,
            ),
        );
    };
    let consumed = auth
        .store
        .take_login_attempt(
            &SecretDigest::identify(ATTEMPT_DOMAIN, state),
            &SecretDigest::identify(BINDING_DOMAIN, binding),
        )
        .await;
    let consumed = consumed.map(|value| {
        value.map(|attempt| {
            let actor_link = attempt.actor_link_intent.is_some();
            (attempt, actor_link)
        })
    });
    let (attempt, scope_allowed) = match accept_consumed_attempt(consumed, actor_links) {
        ConsumedAttempt::Use(attempt) => (attempt, true),
        ConsumedAttempt::RefuseScope(attempt) => (attempt, false),
        ConsumedAttempt::Missing => {
            return silent::fallback(
                callback_has_silent_state(state.as_bytes()),
                None,
                login_failure(StatusCode::BAD_REQUEST, "login_state_invalid", None),
            )
        }
        ConsumedAttempt::StoreError(error) => {
            tracing::error!(error = %error, "could not consume login attempt");
            return silent::fallback(
                callback_has_silent_state(state.as_bytes()),
                None,
                store_failure(),
            );
        }
    };
    let mut response = if scope_allowed {
        complete_callback(&auth, &params, &headers, &attempt, binding).await
    } else {
        auth.http_projection
            .refusal(crate::auth::http_projection::Refusal::SandboxBackendUnavailable)
    };
    let cleanup = plan_callback_cleanup(
        response.headers().contains_key(header::SET_COOKIE),
        attempt.silent,
        response.status().is_redirection(),
    );
    if cleanup.revoke_binding {
        if let Err(error) = auth.revoke_browser_binding(binding).await {
            tracing::error!(error = %error, "could not cancel browser login");
            return silent::fallback(
                attempt.silent,
                attempt.return_to.as_deref(),
                store_failure(),
            );
        }
    }
    if cleanup.replace_with_return_redirect {
        response = Redirect::to(callback_target(attempt.return_to.as_deref())).into_response();
    }
    response.headers_mut().append(
        header::SET_COOKIE,
        issued_cookie(&cookie_name, "", auth.secure_cookies(), 0),
    );
    response
}

// Also applies the callback custody, registration, standing and persistence rules before issuing the browser cookie.
// formal: core — Observe and apply the sign-in decisions in order and publish only after the actor-link completion. | login_callback_rules::callback_release
async fn complete_callback(
    auth: &Arc<AuthState>,
    params: &CallbackParams,
    headers: &HeaderMap,
    attempt: &LoginAttempt,
    binding: &str,
) -> Response {
    let AuthMode::Provider {
        client_id,
        client_secret,
        public_url,
        ..
    } = &auth.mode
    else {
        unreachable!("provider callback checked before consuming state")
    };
    let remaining = attempt
        .expires_at
        .duration_since(SystemTime::now())
        .ok()
        .map(|remaining| remaining.as_nanos());
    match select_callback_custody(remaining, attempt.custody_reserved) {
        CallbackCustody::Expired => {
            return login_failure(StatusCode::BAD_REQUEST, "login_state_expired", None);
        }
        CallbackCustody::Continue => {}
        CallbackCustody::Reserve => {
            // Predecessors did not reserve custody; adopt their live attempt before provider IO.
            let reservation = auth
                .store
                .reserve_browser_login(
                    SecretDigest::identify(AUTH_COOKIE_DOMAIN, binding),
                    attempt.expires_at,
                )
                .await;
            match select_callback_write(reservation) {
                CallbackWrite::Committed => {}
                CallbackWrite::Superseded => {
                    return login_failure(StatusCode::UNAUTHORIZED, "login_superseded", None);
                }
                CallbackWrite::Failed(_) => return store_failure(),
            }
        }
    }
    if attempt.silent {
        if let Some(response) =
            silent::declined_callback(auth, attempt, params.error.as_deref(), headers, binding)
                .await
        {
            return response;
        }
    }
    let code = match select_callback_code(params.error.as_deref(), params.code.as_deref()) {
        CallbackCode::Cancelled => {
            return login_failure(StatusCode::UNAUTHORIZED, "login_cancelled", None);
        }
        CallbackCode::Missing => {
            return login_failure(StatusCode::BAD_REQUEST, "login_code_missing", None);
        }
        CallbackCode::Exchange(code) => code,
    };
    let metadata = match callback_provider_result(CallbackProviderStage::Discovery, auth.metadata().await) {
        Ok(metadata) => metadata,
        Err(response) => return response,
    };
    let redirect_uri = format!("{}/auth/callback", public_url.trim_end_matches('/'));
    let sent = auth
        .http
        .post(&metadata.token_endpoint)
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri.as_str()),
            ("client_id", client_id.as_str()),
            ("client_secret", client_secret.as_str()),
            ("code_verifier", attempt.verifier.expose()),
        ])
        .send()
        .await;
    let response = match callback_provider_result(CallbackProviderStage::Exchange, sent) {
        Ok(response) => response,
        Err(response) => return response,
    };
    if !crate::service_consent_rules::consent_json_status(response.status().as_u16()) {
        return provider_failure(
            callback_provider_failure_code(CallbackProviderStage::Exchange),
            format!(
                "identity token endpoint returned HTTP {}",
                response.status().as_u16()
            ),
        );
    }
    let decoded = response
        .json::<TokenResponse>()
        .await
        .map(|token| CallbackToken {
            access_token: token.access_token,
            refresh_token: token.refresh_token,
            expires_in: token.expires_in,
        });
    let Some(token) = select_callback_token(decoded) else {
        return provider_failure(
            callback_provider_failure_code(CallbackProviderStage::Exchange),
            "invalid token response",
        );
    };
    let lifetime = Duration::from_secs(callback_lifetime_seconds(token.expires_in));
    let identity = identity::resolve_subject(auth, &metadata, &token.access_token).await;
    let (subject, permission_names, profile) =
        match callback_provider_result(CallbackProviderStage::Identity, identity) {
            Ok(identity) => identity,
            Err(response) => return response,
        };
    // Registration is decided before the subject is persisted or a browser
    // login is minted (platform spend decision 25). The caller clears the
    // binding cookie and, as no cookie is set here, cancels the browser login.
    match select_callback_registration(auth.admit_registration(&subject).await) {
        CallbackRegistration::Closed => return super::super::records::registration_closed(None),
        CallbackRegistration::Proceed => {}
        CallbackRegistration::Failed(error) => {
            tracing::error!(error = %error, "could not read the platform admission state");
            return store_failure();
        }
    }
    let authorization = crate::permissions::capabilities_from_permissions(permission_names);
    match account_standing_verdict(auth.standing.authoritative(&subject).await.ok()) {
        StandingVerdict::Allow => {}
        StandingVerdict::Erasing => return auth.deletion_problem(),
        StandingVerdict::Unavailable => return store_failure(),
    }
    let audit = crate::request_audit::bind(crate::request_audit::VerifiedActor {
        subject: subject.clone(),
        channel: layer2_core::ActivityChannel::Web,
        credential: crate::request_audit::Credential::WebSession,
        scope: "personal",
    })
    .await;
    if let Some(response) = persistence_failure(CallbackPersistenceStage::Audit, audit) {
        return response;
    }
    let stored = auth
        .store_sign_in(
            subject.clone(),
            DurableSubjectTokens {
                access_token: SecretValue::new(token.access_token),
                refresh_token: token.refresh_token.map(SecretValue::new),
                expires_at: SystemTime::now() + lifetime,
            },
            authorization,
            profile.clone(),
        )
        .await;
    if let Some(response) = persistence_failure(CallbackPersistenceStage::Subject, stored) {
        return response;
    }
    auth.note_sign_in(&subject, &profile).await;
    let start_plan = callback_explicit_start(attempt.silent, attempt.started_at);
    let derived_start = if matches!(start_plan, ExplicitStart::FromExpiry) {
        attempt.expires_at.checked_sub(ATTEMPT_LIFETIME)
    } else {
        None
    };
    let explicit_started_at = observe_callback_start(start_plan, derived_start, SystemTime::UNIX_EPOCH);
    // Never turn a pre-authentication secret into authenticated authority.
    let browser_login = random_token();
    let completion = auth
        .store
        .complete_browser_login(
            &SecretDigest::identify(AUTH_COOKIE_DOMAIN, binding),
            BrowserLogin {
                id: SecretDigest::identify(AUTH_COOKIE_DOMAIN, &browser_login),
                subject: subject.clone(),
                expires_at: SystemTime::now() + AUTH_COOKIE_LIFETIME,
            },
            explicit_started_at,
        )
        .await;
    match select_callback_write(completion) {
        CallbackWrite::Committed => {}
        CallbackWrite::Superseded => {
            return login_failure(StatusCode::UNAUTHORIZED, "login_superseded", None);
        }
        CallbackWrite::Failed(error) => {
            tracing::error!(error=%error,"could not complete browser login");
            return store_failure();
        }
    }
    let completion = auth
        .retain_actor_login_completion(attempt, &browser_login, &subject)
        .await;
    let Some((destination, explicit_started_at)) = callback_release(
        completion,
        attempt.return_to.as_deref(),
        explicit_started_at,
    ) else {
        return login_failure(StatusCode::FORBIDDEN, "actor_login_intent_expired", None);
    };
    let mut response = Redirect::to(destination).into_response();
    response.headers_mut().append(
        header::SET_COOKIE,
        issued_cookie(
            AUTH_COOKIE,
            &browser_login,
            auth.secure_cookies(),
            AUTH_COOKIE_LIFETIME.as_secs(),
        ),
    );
    if let Some(started) = explicit_started_at {
        crate::auth::silent_preference::record_sign_in(
            &mut response,
            &SecretDigest::identify(AUTH_COOKIE_DOMAIN, binding),
            started,
            auth.secure_cookies(),
        );
    }
    response
}

// formal: core — Project the original provider error and its proved public code. | login_callback_rules::observe_callback_provider
fn callback_provider_result<T, E: ToString>(
    stage: CallbackProviderStage,
    observed: Result<T, E>,
) -> Result<T, Response> {
    observe_callback_provider(stage, observed).map_err(|(code, error)| provider_failure(code, error))
}

// formal: core — Project the proved persistence refusal into the existing HTTP response and diagnostic. | login_callback_rules::callback_persistence_refusal
fn persistence_failure(
    stage: CallbackPersistenceStage,
    write: Result<(), layer2_core::StoreError>,
) -> Option<Response> {
    let refusal = callback_persistence_refusal(stage, write)?;
    if let CallbackPersistenceRefusal::SubjectWriteFailed(error) = refusal {
        tracing::error!(error = %error, "could not persist signed-in subject");
    }
    Some(store_failure())
}

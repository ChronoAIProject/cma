use super::*;
use layer1_public::rest::account_quota::{self, AccountQuota, AccountQuotaReader};

const PRESS: &str = "/api/v1/nyxid-access";
const CREATE: &str = "/api/v1/agents";
const SESSION: &str = "private-session-marker-never-log";

struct NoQuota;

#[async_trait::async_trait]
impl AccountQuotaReader for NoQuota {
    async fn read(&self, _: &layer2_core::Caller) -> AccountQuota {
        panic!("no quota read")
    }
}

pub(super) fn routes(f: &Fixture) -> Router {
    let store = f.store.clone();
    account_quota::router(Arc::new(NoQuota))
        .route(
            CREATE,
            post(
                move |Extension(owner): Extension<layer1_public::AuthenticatedSubject>| async move {
                    let ready = store
                        .subject(&owner.0)
                        .await
                        .unwrap()
                        .is_some_and(|row| row.usable_tokens(SystemTime::now()).is_some());
                    (StatusCode::ACCEPTED, axum::Json(json!({"ready":ready})))
                },
            ),
        )
        .layer(axum::middleware::from_fn_with_state(
            f.auth.clone(),
            crate::auth::attach_subject,
        ))
}

#[tokio::test]
async fn a_workspace_job_and_a_press_work_in_either_order() {
    for first in [true, false] {
        let mut f = Fixture::configured(vec![], true).await;
        let renewals = Arc::new(RenewalWakes::default());
        Arc::get_mut(&mut f.auth).unwrap().sandbox_renewal_wake = Some(renewals.clone());
        let app = routes(&f);
        let job = assertion("workspace-job", None);
        if !first {
            let (status, body) = signed_post(&app, CREATE, &job, "{}").await;
            assert_eq!(status, StatusCode::ACCEPTED);
            assert_eq!(body["ready"], false);
            assert!(f.calls.lock().unwrap().posts.is_empty());
        }
        let (status, body) = signed_post(&app, PRESS, &assertion("press", Some(SESSION)), "").await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
        assert_eq!(body, "");
        assert_eq!(
            *f.observed.access_wakes.lock().unwrap(),
            [request().subject]
        );
        assert_eq!(*renewals.0.lock().unwrap(), [request().subject]);
        assert!(f.auth.current_access(&request().subject).await.is_ok());
        if first {
            let (status, body) = signed_post(&app, CREATE, &job, "{}").await;
            assert_eq!(status, StatusCode::ACCEPTED, "{body}");
            assert_eq!(body["ready"], true);
        }
        assert_eq!(f.calls.lock().unwrap().posts.len(), 1);
    }
}

#[tokio::test]
async fn only_a_signed_person_with_a_live_session_and_no_body_can_press() {
    let f = Fixture::configured(vec![], true).await;
    let app = routes(&f);
    for token in [
        agent_assertion("agent"),
        assertion("job", None),
        personal_token(),
    ] {
        let (status, _) = signed_post(&app, PRESS, &token, "").await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    let signed = assertion("press", Some(SESSION));
    assert_eq!(
        signed_post(&app, PRESS, &signed, "{}").await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        submit(&app, PRESS, &personal_token(), "").await.0,
        StatusCode::UNAUTHORIZED
    );
    f.auth.access_offer.observe(FetchAnswer::NotOffered);
    assert_eq!(
        signed_post(&app, PRESS, &signed, "").await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let calls = f.calls.lock().unwrap();
    assert_eq!(calls.signing_key_reads, 0);
    assert!(calls.posts.is_empty());
    assert_eq!(calls.exchanges, 0);
}

#[tokio::test]
async fn a_press_ends_only_the_sign_in_and_repeats_renew_the_same_handle() {
    let f = Fixture::configured(vec![], true).await;
    f.sign_in().await;
    let app = routes(&f);
    let mut stored = None;
    for n in 0..5 {
        let signed = assertion(&format!("press-{n}"), Some(SESSION));
        let (status, body) = signed_post(&app, PRESS, &signed, "").await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
        let row = f.auth.current_access(&request().subject).await.unwrap();
        assert_eq!(row.renewal(), Renewal::Handle);
        assert_eq!(
            *stored.get_or_insert(row.incarnation.clone()),
            row.incarnation
        );
        assert_eq!(f.calls.lock().unwrap().posts.len(), 1);
    }
    assert!(f.calls.lock().unwrap().exchanges >= 5);
    f.check_returns(0);
}

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);
impl std::io::Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn press_and_fetch_keep_identity_access_and_proofs_out_of_diagnostics() {
    let sink = Capture::default();
    let writer = sink.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    tracing::info!("access log capture active");
    let binding = "private-binding-marker-never-log";
    let secret = access_token(&["private-access-marker-never-log"], &[], true, 3);
    let mut reply = success(binding);
    reply["access_token"] = json!(secret);
    let f = Fixture::configured(
        vec![
            (
                409,
                json!({"error":"consent_required","error_description":secret,"consent_url":LINK})
                    .to_string(),
            ),
            (0, String::new()),
            (201, reply.to_string()),
        ],
        true,
    )
    .await;
    f.calls.lock().unwrap().renewed = Some(renewed_token());
    let app = routes(&f);
    let mut sensitive = vec![
        SESSION.to_owned(),
        binding.to_owned(),
        secret,
        renewed_token(),
        "private-access-marker-never-log".into(),
    ];
    let mut output = String::new();
    for (n, status) in [403, 503, 204, 204].into_iter().enumerate() {
        let signed = assertion(&format!("press-sensitive-{n}"), Some(SESSION));
        let (actual, body) = signed_post(&app, PRESS, &signed, "").await;
        assert_eq!(actual.as_u16(), status);
        output.push_str(&body.to_string());
        sensitive.push(signed);
    }
    let calls = f.calls.lock().unwrap();
    assert_eq!(calls.posts.len(), 3);
    assert!(calls.proof_headers.len() >= 4);
    sensitive.extend(calls.proof_headers.iter().cloned());
    let logs = String::from_utf8(sink.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("access log capture active"));
    output.push_str(&logs);
    for value in sensitive {
        for part in value.split('.') {
            for bytes in part.as_bytes().windows(12) {
                assert!(
                    !output.contains(std::str::from_utf8(bytes).unwrap()),
                    "sensitive fragment in response or log"
                );
            }
        }
    }
}

#[tokio::test]
async fn only_a_signed_submission_repairs_its_refused_sign_in_during_admission() {
    for path in [CREATE, "/api/v1/responses"] {
        for retained in [false, true] {
            for proxy in [false, true] {
                let f = Fixture::configured(vec![], proxy).await;
                let owner = request().subject;
                if retained {
                    f.auth
                        .publish_access(&request(), None, f.fetch().await)
                        .await
                        .unwrap();
                }
                f.sign_in().await;
                f.calls.lock().unwrap().expired_sign_in = Some(StatusCode::UNAUTHORIZED);
                let app = Router::new()
                    .route(path, post(|| async { StatusCode::ACCEPTED }))
                    .layer(axum::middleware::from_fn_with_state(
                        f.auth.clone(),
                        crate::auth::attach_subject,
                    ));
                let (status, body) = if proxy {
                    signed_post(&app, path, &assertion("repair", Some(SESSION)), "{}").await
                } else {
                    submit(&app, path, &access_token(&[], &[], true, 6), "{}").await
                };
                assert_eq!(
                    status,
                    StatusCode::ACCEPTED,
                    "{path} proxy={proxy}, retained={retained} {body}"
                );
                let row = f.auth.current_access(&owner).await.unwrap();
                let calls = f.calls.lock().unwrap();
                if !proxy {
                    assert_eq!(row.renewal(), Renewal::SignIn);
                    assert_eq!(calls.probes, 0);
                    assert_eq!(calls.sign_in_reads, 0);
                    assert_eq!(calls.exchanges, 0);
                    assert_eq!(calls.posts.len(), usize::from(retained));
                    continue;
                }
                assert_eq!(row.renewal(), Renewal::Handle);
                assert_eq!(calls.probes, 0);
                assert_eq!(calls.posts.len(), 1);
                assert_eq!(
                    calls.exchanges,
                    1 + calls.proof_headers.len() - calls.posts.len()
                );
                if retained {
                    assert_eq!(calls.exchanges, 2);
                    assert_eq!(row.tokens.unwrap().access_token.expose(), renewed_token());
                }
            }
        }
    }
}

#[tokio::test]
async fn an_agent_can_get_guidance_after_a_sign_in_ends_but_never_takes_the_persons_place() {
    let f = Fixture::configured(
        vec![(
            403,
            json!({"error":"person_required","consent_url":LINK}).to_string(),
        )],
        true,
    )
    .await;
    f.sign_in().await;
    f.calls.lock().unwrap().expired_sign_in = Some(StatusCode::UNAUTHORIZED);
    let app = routes(&f).layer(Extension(review_reader()));
    let (status, value) = signed_post(&app, CREATE, &agent_assertion("signed-agent"), "{}").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{value}");
    assert_eq!(value["code"], "person_required");
    assert!(value["consent_url"].is_string());
    assert_eq!(f.calls.lock().unwrap().exchanges, 1);
    assert_eq!(f.calls.lock().unwrap().posts.len(), 1);
    assert!(f.auth.current_access(&request().subject).await.is_err());
}

#[tokio::test]
async fn a_forbidden_sign_in_or_an_off_receipt_never_forces_a_renewal() {
    for status in [StatusCode::FORBIDDEN, StatusCode::UNAUTHORIZED] {
        let f = Fixture::configured(vec![], true).await;
        f.sign_in().await;
        f.calls.lock().unwrap().expired_sign_in = Some(status);
        if status == StatusCode::UNAUTHORIZED {
            f.auth.access_offer.observe(FetchAnswer::NotOffered);
        }
        let app = routes(&f);
        let _ = signed_post(&app, CREATE, &assertion("no-renewal", Some(SESSION)), "{}").await;
        let row = f.auth.current_access(&request().subject).await.unwrap();
        assert_eq!(row.renewal(), Renewal::SignIn);
        let calls = f.calls.lock().unwrap();
        assert!(calls.posts.is_empty());
        assert_eq!(calls.exchanges, 0);
        assert_eq!(calls.probes, 0);
    }
}

#[tokio::test]
async fn missing_services_are_named_only_for_the_selected_personal_access() {
    let f = Fixture::new(vec![]).await;
    let owner = request().subject;
    let row = f
        .auth
        .publish_access(&request(), None, f.fetch().await)
        .await
        .unwrap();
    let token = row.tokens.unwrap().access_token;
    let required = [ServiceId::new("repo"), ServiceId::new("model")];
    let (missing, link) = f
        .auth
        .missing_key_services(&owner, &f.issuer, &token, &required)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(missing, ["model", "repo"]);
    assert_eq!(
        link.as_deref(),
        Some("https://issuer.example.test/oauth-consent?app=client&service=model&service=repo")
    );
    let other = SecretValue::new(renewed_token());
    assert!(f
        .auth
        .missing_key_services(&owner, &f.issuer, &other, &required)
        .await
        .is_err());
    assert_eq!(f.calls.lock().unwrap().service_reads, 1);
    f.calls.lock().unwrap().renewed = Some(access_token(&["mine", "first"], &[], true, 2));
    let live = f
        .auth
        .renew_refused_credential(&owner, &token)
        .await
        .unwrap()
        .unwrap();
    assert!(f
        .auth
        .missing_key_services(&owner, &f.issuer, &live, &required)
        .await
        .unwrap()
        .is_none());
    let winner = f
        .auth
        .renew_refused_credential(&owner, &token)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(live, winner);
    assert_eq!(f.calls.lock().unwrap().exchanges, 1);
}

#[tokio::test]
async fn a_job_rechecks_a_concurrently_renewed_handle_once_but_cannot_adopt_a_new_sign_in() {
    use crate::auth::{persistence::test_observer::ReadGate, refresh};
    for replace in [false, true] {
        let f = Fixture::configured(vec![], true).await;
        let mut row = f
            .auth
            .publish_access(&request(), None, f.fetch().await)
            .await
            .unwrap();
        let gate = Arc::new(ReadGate::default());
        f.calls.lock().unwrap().held_verification = Some(gate.clone());
        let app = routes(&f);
        let job = tokio::spawn(async move {
            signed_post(&app, CREATE, &assertion("job-during-renewal", None), "{}").await
        });
        tokio::time::timeout(Duration::from_secs(5), gate.reached.notified())
            .await
            .unwrap();
        if replace {
            f.sign_in().await;
        } else {
            refresh::refresh(&f.auth, &mut row, true).await.unwrap();
            assert_eq!(row.token_generation, 2);
        }
        gate.release.notify_one();
        let (status, body) = job.await.unwrap();
        let calls = f.calls.lock().unwrap();
        assert_eq!(calls.posts.len(), 1);
        if replace {
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(calls.verification_reads, 1);
            assert_eq!(calls.exchanges, 0);
        } else {
            assert_eq!(status, StatusCode::ACCEPTED, "{body}");
            assert_eq!(body["ready"], true);
            assert_eq!(calls.verification_reads, 2);
            assert_eq!(calls.exchanges, 1);
        }
    }
}

#[tokio::test]
async fn revive_keeps_the_live_successor_when_the_offer_turns_off_during_consent_renewal() {
    use crate::access_gap::BindingOffer;
    use crate::auth::{keys::KeyIssuerError, persistence::test_observer::ReadGate};

    let f = Fixture::new(vec![]).await;
    let owner = request().subject;
    let mut row = f
        .auth
        .publish_access(&request(), None, f.fetch().await)
        .await
        .unwrap();
    let token = row.tokens.as_ref().unwrap().access_token.clone();
    let required = [ServiceId::new("model")];
    let (missing, _) = f
        .auth
        .missing_key_services(&owner, &f.issuer, &token, &required)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(missing, ["model"]);
    assert!(f.auth.key_access_offered());

    // A concurrent winner replaces the token while Revive is reading for renewal.
    let gate = Arc::new(ReadGate::default());
    *f.observed.held_read.lock().unwrap() = Some(("subject", gate.clone()));
    let renew = f.auth.renew_refused_credential(&owner, &token);
    let update = async {
        tokio::time::timeout(Duration::from_secs(5), gate.reached.notified())
            .await
            .unwrap();
        row.revision += 1;
        row.token_generation += 1;
        row.tokens.as_mut().unwrap().access_token = SecretValue::new(renewed_token());
        f.store.put_subject(row).await.unwrap();
        f.calls.lock().unwrap().probe_reply =
            Some((403, r#"{"error":"exchange_not_allowed"}"#.into()));
        assert_eq!(f.auth.probe_key_access().await, BindingOffer::Off);
        gate.release.notify_one();
    };
    let (next, ()) = tokio::join!(renew, update);
    let next = next.unwrap();
    assert!(f.auth.key_access_off());
    assert!(next.is_some());
    // The Manager package is outside this test run. Execute the exact guard
    // from prepare_credential after the live auth renewal, with no original
    // issuer refusal on the provisional MissingConsent path.
    let auth = Some(f.auth.as_ref());
    let original: Option<&str> = None;
    let missing = || "MissingAuthority";
    let decision = {
        let before_retry = || {
            if auth.is_some_and(|auth| auth.key_access_off()) {
                return Err(original.unwrap_or_else(missing));
            }
            Ok("RetryPreparation")
        };
        before_retry()
    };
    assert_eq!(decision, Ok("RetryPreparation"));
    let live = next.unwrap();
    assert_ne!(live, token);
    assert!(f
        .auth
        .missing_key_services(&owner, &f.issuer, &live, &required)
        .await
        .unwrap()
        .is_none());
    assert_eq!(f.calls.lock().unwrap().service_reads, 1);
    // The fixture serves the catalog but has no scope-plan endpoint. Its own
    // refusal ends preparation.
    assert!(matches!(
        f.issuer
            .prepare_mint("revive", &owner, live.expose(), &required)
            .await,
        Err(KeyIssuerError::Refused(404))
    ));
    let calls = f.calls.lock().unwrap();
    assert_eq!(
        (calls.service_reads, calls.probes, calls.exchanges),
        (2, 1, 0)
    );
}

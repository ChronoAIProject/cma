use super::*;
use crate::auth::{
    bearer_authorization::BearerUse,
    binding::tests::{key, reserved},
    identity::request_for_routed_bearer,
};
use layer2_core::{
    account_deletion::{AccountDeletionError, AccountStanding},
    sandbox::{
        binding::{BindingAccessService, BindingStore},
        InMemorySandboxStore,
    },
};

#[tokio::test]
async fn an_offer_cannot_turn_an_inactive_or_rejected_bearer_into_an_exchange() {
    for (usage, response) in [
        (BearerUse::Submission, json!({"active":false,"sub":"owner"})),
        (
            BearerUse::Profile,
            json!({"active":true,"sub":"different","permissions":["cma:sandbox:use"]}),
        ),
    ] {
        let f = Fixture::new(vec![]).await;
        f.calls.lock().unwrap().introspection_override = Some(response);
        let mut call = matched("POST", "/api/v1/agents", "").await;
        assert!(call.submission() && f.auth.key_access_offered());
        let result = request_for_routed_bearer(
            &f.auth,
            access_token(&[], &[], true, 1),
            usage,
            Some(&mut call),
        )
        .await
        .unwrap();
        assert!(result.is_none());
        assert!(!call.refused() && call.first_renewal.is_none());
        assert!(f.observed.reads.lock().unwrap().is_empty());
        let calls = f.calls.lock().unwrap();
        assert_eq!(calls.introspections, 1);
        assert!(calls.posts.is_empty());
    }
}

#[tokio::test]
async fn a_known_forwarded_key_stops_before_the_access_mark_and_binding_request() {
    for known in [true, false] {
        let mut f = Fixture::configured(vec![], true).await;
        let store = Arc::new(InMemorySandboxStore::default());
        let forwarded = key();
        if known {
            store
                .save_binding(None, reserved(&forwarded))
                .await
                .unwrap();
        }
        Arc::get_mut(&mut f.auth).unwrap().bindings = Some(BindingAccessService::new(store));
        let token = agent_assertion("forwarded");
        let identity = f
            .auth
            .identity_proxy
            .as_ref()
            .unwrap()
            .verify(&token)
            .await
            .unwrap();
        assert!(!identity.person);
        let mut call = matched("POST", "/api/v1/agents", "").await;
        let row = call
            .proxy(
                &f.auth,
                &request(),
                &identity,
                &token,
                Some(forwarded.expose().to_owned()),
                None,
            )
            .await
            .unwrap();
        assert_eq!(row.is_some(), !known);
        assert_eq!(call.first_renewal.is_some(), !known);
        let reads = f.observed.reads.lock().unwrap();
        assert_eq!(
            reads.iter().filter(|(op, _)| *op == "access_mark").count(),
            usize::from(!known)
        );
        assert_eq!(f.calls.lock().unwrap().posts.len(), usize::from(!known));
    }
}

#[tokio::test]
async fn a_failed_or_negative_waiting_read_stops_before_the_mark() {
    for (id, failed, permitted) in [
        ("waiting", true, false),
        ("other", false, false),
        ("waiting", false, true),
    ] {
        let f = Fixture::new(vec![(409, json!({"error":"proof_used"}).to_string())]).await;
        f.observed.fail_waiting_read.store(failed, Ordering::SeqCst);
        let mut call = matched("GET", "/api/v1/agent-lifecycle/{id}", id).await;
        let result = call
            .acquire(
                &f.auth,
                &request(),
                "owner",
                None,
                Caller::Person,
                Evidence::Identity("fixture"),
            )
            .await;
        assert!(result.is_none() && !call.refused());
        let reads: Vec<_> = f
            .observed
            .reads
            .lock()
            .unwrap()
            .iter()
            .map(|(name, _)| *name)
            .filter(|name| matches!(*name, "waiting" | "access_mark"))
            .collect();
        if permitted {
            assert_eq!(reads, ["waiting", "access_mark"]);
        } else {
            assert_eq!(reads, ["waiting"]);
        }
        assert_eq!(f.calls.lock().unwrap().posts.len(), usize::from(permitted));
    }
}

struct StandingAtMark {
    reads: Arc<ObservedAuthStore>,
    calls: Arc<Mutex<Calls>>,
    checks: Mutex<Vec<usize>>,
    close_after_mark: bool,
}

#[async_trait::async_trait]
impl AccountStanding for StandingAtMark {
    async fn erasing(&self, owner: &SubjectId) -> Result<bool, AccountDeletionError> {
        assert_eq!(owner, &request().subject);
        let marks = self
            .reads
            .reads
            .lock()
            .unwrap()
            .iter()
            .filter(|(op, _)| *op == "access_mark")
            .count();
        assert!(self.calls.lock().unwrap().posts.is_empty());
        self.checks.lock().unwrap().push(marks);
        Ok(self.close_after_mark && marks > 0)
    }
}

#[tokio::test]
async fn both_acquisition_paths_check_standing_after_the_mark_and_before_the_post() {
    for press in [false, true] {
        for close_after_mark in [false, true] {
            let mut f = Fixture::configured(
                vec![(409, json!({"error":"proof_used"}).to_string())],
                press,
            )
            .await;
            let standing = Arc::new(StandingAtMark {
                reads: f.observed.clone(),
                calls: f.calls.clone(),
                checks: Mutex::default(),
                close_after_mark,
            });
            Arc::get_mut(&mut f.auth).unwrap().standing = standing.clone();
            let (status, body) = if press {
                signed_post(
                    &press_tests::routes(&f),
                    "/api/v1/nyxid-access",
                    &assertion("fenced", Some("session")),
                    "",
                )
                .await
            } else {
                let mut call = matched("POST", "/api/v1/agents", "").await;
                let result = request_for_routed_bearer(
                    &f.auth,
                    access_token(&[], &[], true, 2),
                    BearerUse::Submission,
                    Some(&mut call),
                )
                .await
                .unwrap();
                assert!(result.is_some());
                read_response(call.refusal.unwrap()).await
            };
            if close_after_mark {
                assert_eq!(
                    (status, body),
                    read_response(f.auth.deletion_problem()).await
                );
            } else {
                assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
            }
            assert_eq!(
                *standing.checks.lock().unwrap(),
                if press { vec![0, 1] } else { vec![1] }
            );
            assert_eq!(
                f.calls.lock().unwrap().posts.len(),
                usize::from(!close_after_mark)
            );
        }
    }
}

#[tokio::test]
async fn a_new_press_dispatches_both_receipts_and_an_empty_body_only_after_publication() {
    use layer1_public::{rest::account_quota::AccessReady, AuthenticatedSubject};
    use std::sync::atomic::AtomicUsize;

    for accepted in [false, true] {
        let reply = if accepted {
            (201, success("published"))
        } else {
            (409, json!({"error":"proof_used"}))
        };
        let f = Fixture::configured(vec![(reply.0, reply.1.to_string())], true).await;
        let dispatched = Arc::new(AtomicUsize::new(0));
        let runs = dispatched.clone();
        let store = f.store.clone();
        let app = Router::new()
            .route(
                "/api/v1/nyxid-access",
                post(move |req: Request| {
                    let runs = runs.clone();
                    let store = store.clone();
                    async move {
                        runs.fetch_add(1, Ordering::SeqCst);
                        let owner = req
                            .extensions()
                            .get::<AuthenticatedSubject>()
                            .unwrap()
                            .0
                            .clone();
                        assert_eq!(owner, request().subject);
                        assert!(req.extensions().get::<AccessReady>().is_some());
                        assert!(to_bytes(req.into_body(), 0).await.unwrap().is_empty());
                        assert!(store
                            .subject(&owner)
                            .await
                            .unwrap()
                            .unwrap()
                            .access_handle
                            .is_some());
                        StatusCode::NO_CONTENT
                    }
                }),
            )
            .layer(axum::middleware::from_fn_with_state(
                f.auth.clone(),
                crate::auth::attach_subject,
            ));
        let req = axum::http::Request::post("/api/v1/nyxid-access")
            .header(
                crate::auth::nyxid_proxy::HEADER,
                assertion("dispatch", Some("session")),
            )
            .body(Body::empty())
            .unwrap();
        let response = app.oneshot(req).await.unwrap();
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        assert_eq!(
            response.status(),
            if accepted {
                StatusCode::NO_CONTENT
            } else {
                StatusCode::SERVICE_UNAVAILABLE
            }
        );
        assert_eq!(dispatched.load(Ordering::SeqCst), usize::from(accepted));
        assert_eq!(f.calls.lock().unwrap().posts.len(), 1);
    }
}

#[tokio::test]
async fn press_denials_and_a_missing_provider_precede_the_first_offer_read() {
    for (proof_required, provider, expected, samples) in [
        (true, false, StatusCode::UNAUTHORIZED, 0),
        (true, true, StatusCode::UNAUTHORIZED, 0),
        (false, false, StatusCode::SERVICE_UNAVAILABLE, 0),
        (false, true, StatusCode::BAD_REQUEST, 1),
    ] {
        let mut f = Fixture::configured(vec![], true).await;
        let auth = Arc::get_mut(&mut f.auth).unwrap();
        auth.proxy_require_request_proof = proof_required;
        if !provider {
            auth.mode = AuthMode::Trusted {
                subject: "owner".into(),
            };
        }
        let app = press_tests::routes(&f);
        let path = "/api/v1/nyxid-access";
        assert_eq!(
            signed_post(&app, path, "", "").await.0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(f.auth.access_offer.samples.load(Ordering::Relaxed), 0);
        let valid = assertion("order", Some("session"));
        assert_eq!(signed_post(&app, path, &valid, "{}").await.0, expected);
        assert_eq!(f.auth.access_offer.samples.load(Ordering::Relaxed), samples);
        assert_eq!(f.calls.lock().unwrap().signing_key_reads, 0);
    }
}

#[tokio::test]
async fn a_failed_renewal_stops_before_the_second_ordinary_offer_read() {
    let f = Fixture::new(vec![]).await;
    let mut owner = f
        .auth
        .publish_access(&request(), None, f.fetch().await)
        .await
        .unwrap();
    owner.revision = i64::MAX as u64;
    owner.tokens.as_mut().unwrap().expires_at = SystemTime::UNIX_EPOCH;
    f.store.put_subject(owner).await.unwrap();
    let mut caller = request();
    caller.delegated_credential = Some(personal_token());
    let mut call = matched("POST", "/api/v1/agents", "").await;
    let before = f.auth.access_offer.samples.load(Ordering::Relaxed);
    call.bearer(&f.auth, &caller, &caller.subject)
        .await
        .unwrap();
    assert_eq!(
        call.refusal.unwrap().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    // Entry, then the handle's renewal gate. The exhausted revision stops the claim.
    assert_eq!(
        f.auth.access_offer.samples.load(Ordering::Relaxed) - before,
        2
    );
    let calls = f.calls.lock().unwrap();
    assert_eq!((calls.exchanges, calls.posts.len()), (0, 1));
}

struct UnreadStanding;

#[async_trait::async_trait]
impl AccountStanding for UnreadStanding {
    async fn erasing(&self, _: &SubjectId) -> Result<bool, AccountDeletionError> {
        Err(AccountDeletionError::Unavailable)
    }
}

#[tokio::test]
async fn closed_and_unread_standing_stop_before_the_offer_sample() {
    for closed in [true, false] {
        let mut f = Fixture::new(vec![]).await;
        Arc::get_mut(&mut f.auth).unwrap().standing = if closed {
            Arc::new(StandingAtMark {
                reads: f.observed.clone(),
                calls: f.calls.clone(),
                checks: Mutex::default(),
                close_after_mark: true,
            })
        } else {
            Arc::new(UnreadStanding)
        };
        let mut call = matched("POST", "/api/v1/agents", "").await;
        let row = call
            .acquire(
                &f.auth,
                &request(),
                "owner",
                None,
                Caller::Person,
                Evidence::Identity("earlier"),
            )
            .await;
        assert!(row.is_none() && call.refused());
        assert_eq!(f.auth.access_offer.samples.load(Ordering::Relaxed), 0);
        assert!(f.calls.lock().unwrap().posts.is_empty());
        assert!(f
            .observed
            .reads
            .lock()
            .unwrap()
            .iter()
            .any(|(name, _)| *name == "access_mark"));
    }
}

#[tokio::test]
async fn only_the_complete_published_handle_queues_renewal() {
    use crate::auth::persistence::test_observer::ReadGate;
    for press in [false, true] {
        for other_key in [false, true] {
            let f =
                Fixture::configured(vec![(201, success("same-id").to_string()); 2], press).await;
            let gate = Arc::new(ReadGate::default());
            *f.observed.held_read.lock().unwrap() = Some(("access_mark", gate.clone()));
            let pending = async {
                if press {
                    let app = press_tests::routes(&f);
                    let token = assertion("changed", Some("session"));
                    let (status, _) = signed_post(&app, "/api/v1/nyxid-access", &token, "").await;
                    assert_eq!(status, StatusCode::NO_CONTENT);
                } else {
                    let mut call = matched("POST", "/api/v1/agents", "").await;
                    let row = call
                        .acquire(
                            &f.auth,
                            &request(),
                            "owner",
                            None,
                            Caller::Person,
                            Evidence::Identity("earlier"),
                        )
                        .await
                        .unwrap();
                    assert_eq!(row.access_handle.is_some(), other_key);
                    assert!(!call.refused() && call.first_renewal.is_none());
                }
            };
            let overtake = async {
                tokio::time::timeout(Duration::from_secs(5), gate.reached.notified())
                    .await
                    .unwrap();
                if other_key {
                    // The issuer repeats the ID, but a different proof key won the insert.
                    f.auth
                        .publish_access(&request(), None, f.fetch().await)
                        .await
                        .unwrap();
                } else {
                    f.sign_in().await;
                }
                f.observed.access_wakes.lock().unwrap().clear();
                gate.release.notify_one();
            };
            tokio::join!(pending, overtake);
            assert_eq!(
                f.observed.access_wakes.lock().unwrap().len(),
                usize::from(press)
            );
            assert_eq!(f.calls.lock().unwrap().exchanges, 0);
        }
    }
}

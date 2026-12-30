use super::*;
use axum::http::{header, HeaderMap, HeaderValue};
use layer2_core::account_deletion::{AccountDeletionError, AccountStanding, AvailableAccounts};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
struct Standing(AtomicBool);

#[async_trait]
impl AccountStanding for Standing {
    async fn erasing(&self, _: &SubjectId) -> Result<bool, AccountDeletionError> {
        if self.0.load(Ordering::SeqCst) {
            return Err(AccountDeletionError::Unavailable);
        }
        Ok(false)
    }
}

#[derive(Default)]
struct Membership(AtomicBool);

#[async_trait]
impl OrganizationAuthority for Membership {
    async fn organization_context(
        &self,
        caller: &Caller,
        credential: &str,
        org: &SubjectId,
    ) -> Result<CallerContext, MembershipError> {
        if self.0.load(Ordering::SeqCst) {
            return Err(MembershipError::Unavailable);
        }
        Authority
            .organization_context(caller, credential, org)
            .await
    }

    async fn organization_choices(
        &self,
        caller: &Caller,
        credential: &str,
    ) -> Result<Vec<OrganizationChoice>, MembershipError> {
        Authority.organization_choices(caller, credential).await
    }
}

#[derive(Debug, PartialEq, Eq)]
struct WireError {
    status: StatusCode,
    headers: HeaderMap,
    body: axum::body::Bytes,
}

async fn get(
    f: &Fixture,
    subject: &str,
    id: &str,
    suffix: &str,
    header: Option<&'static str>,
) -> WireError {
    let mut req = request(
        Method::GET,
        &format!("/api/v2/responses/{id}{suffix}"),
        subject,
        None,
        None,
    );
    if let Some(value) = header {
        req.headers_mut()
            .insert("last-event-id", HeaderValue::from_static(value));
    }
    let (parts, body) = f.router.clone().oneshot(req).await.unwrap().into_parts();
    assert!(parts.status.is_client_error() || parts.status.is_server_error());
    WireError {
        status: parts.status,
        headers: parts.headers,
        body: axum::body::to_bytes(body, 4096).await.unwrap(),
    }
}

async fn admitted_response(f: &Fixture) -> String {
    let admitted = create(f, false).await;
    assert_eq!(admitted.status(), StatusCode::OK);
    admitted.headers()["x-cma-response-id"]
        .to_str()
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn response_and_queue_reuse_only_the_callers_opening_check_and_keep_release_fences() {
    use layer2_core::account_deletion::OpeningAccountStanding;
    use std::sync::atomic::AtomicUsize;
    #[derive(Default)]
    struct Counts(AtomicUsize);
    #[async_trait]
    impl AccountStanding for Counts {
        async fn erasing(&self, _: &SubjectId) -> Result<bool, AccountDeletionError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(false)
        }
    }
    let counts = Arc::new(Counts::default());
    let standing: Arc<dyn AccountStanding> = counts.clone();
    let other: Arc<dyn AccountStanding> = Arc::new(AvailableAccounts);
    let f = fixture_with_standing(standing.clone()).await;
    let id = admitted_response(&f).await;
    for (path, saved) in [
        (format!("/api/v2/responses/{id}"), 3),
        (
            format!("/api/v2/agents/agt_fixture/responses/{id}/controls"),
            1,
        ),
        ("/api/v2/agents/agt_fixture/queued-inputs".to_owned(), 1),
    ] {
        let mut reads = Vec::new();
        for (source, subject) in [
            (&standing, "owner-a"),
            (&standing, "other"),
            (&other, "owner-a"),
        ] {
            let proof = OpeningAccountStanding::check(source, &SubjectId::new(subject))
                .await
                .unwrap()
                .unwrap();
            let mut req = request(Method::GET, &path, "owner-a", None, None);
            req.extensions_mut().insert(proof);
            counts.0.store(0, Ordering::SeqCst);
            let response = f.router.clone().oneshot(req).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            reads.push(counts.0.load(Ordering::SeqCst));
        }
        assert!(reads[0] > 0, "missing release fence for {path}");
        assert_eq!(reads[1], reads[0] + saved, "{path}: {reads:?}");
        assert_eq!(reads[2], reads[1], "{path}: {reads:?}");
    }
}

#[tokio::test]
async fn response_read_concealment_matches_the_complete_public_error() {
    for shared in [false, true] {
        let standing = Arc::new(Standing::default());
        let (f, _) =
            fixture_with_events_and_standing(None, false, shared, standing.clone(), false).await;
        let id = admitted_response(&f).await;

        for outage in [false, true] {
            standing.0.store(outage, Ordering::SeqCst);
            for (suffix, cursor_header) in [
                ("", None),
                ("/events", None),
                ("/events?starting_after=invalid", None),
                ("/events", Some("invalid")),
                ("/output", None),
                ("/output?after=invalid", None),
                ("/output?after=legacy:0&after=legacy:1", None),
            ] {
                let missing = get(&f, "unrelated", "resp_absent", suffix, cursor_header).await;
                let foreign = get(&f, "unrelated", &id, suffix, cursor_header).await;
                assert_eq!(
                    missing, foreign,
                    "shared={shared}, outage={outage}, suffix={suffix}"
                );
                assert_eq!(missing.headers[header::CONTENT_TYPE], "application/json");
                if outage && missing.status != StatusCode::UNPROCESSABLE_ENTITY {
                    let owner = get(&f, "owner-a", &id, suffix, cursor_header).await;
                    assert_eq!(owner, missing);
                    assert_eq!(owner.status, StatusCode::SERVICE_UNAVAILABLE);
                    assert_eq!(owner.headers[header::RETRY_AFTER], "1");
                }
            }
        }
    }
}

#[tokio::test]
async fn response_read_concealment_survives_unavailable_membership() {
    for shared in [false, true] {
        let membership = Arc::new(Membership::default());
        let (f, _) = fixture_with_read_dependencies(
            None,
            false,
            shared,
            Arc::new(AvailableAccounts),
            membership.clone(),
            false,
        )
        .await;
        let id = admitted_response(&f).await;
        f.access
            .change_share(
                &context("owner-a"),
                Some("fixture-credential"),
                ShareCommand {
                    selector: ResourceSelector::Agent {
                        agent_id: AgentId("agt_fixture".into()),
                    },
                    change: ShareChange::Create {
                        target_org_id: SubjectId::new("org"),
                        mode: ShareMode::View,
                    },
                    expected_share_revision: None,
                    idempotency_key: "read-concealment".into(),
                },
            )
            .await
            .unwrap();
        membership.0.store(true, Ordering::SeqCst);
        for suffix in ["", "/events", "/output"] {
            let missing = get(&f, "unrelated", "resp_absent", suffix, None).await;
            let foreign = get(&f, "unrelated", &id, suffix, None).await;
            assert_eq!(missing, foreign, "shared={shared}, suffix={suffix}");
            assert_eq!(missing.status, StatusCode::NOT_FOUND);
            assert_eq!(missing.headers[header::CACHE_CONTROL], "private, no-store");
            let owner = f
                .router
                .clone()
                .oneshot(request(
                    Method::GET,
                    &format!("/api/v2/responses/{id}{suffix}"),
                    "owner-a",
                    None,
                    None,
                ))
                .await
                .unwrap();
            assert_eq!(
                owner.status(),
                StatusCode::OK,
                "shared={shared}, suffix={suffix}"
            );
        }
    }
}

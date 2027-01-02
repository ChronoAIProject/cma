use super::*;
use crate::auth::keys::KeyIssuerError;

#[tokio::test]
async fn only_a_selected_token_reads_the_clock_before_skipping() {
    let owner = request().subject;
    let signed_in = Fixture::new(vec![]).await;
    signed_in.sign_in().await;
    let bound = Fixture::new(vec![]).await;
    let row = bound
        .auth
        .publish_access(&request(), None, bound.fetch().await)
        .await
        .unwrap();
    let selected = row.tokens.unwrap().access_token;
    let wrong = SecretValue::new("different".into());
    let need = [ServiceId::new("repo")];
    let reads = std::cell::Cell::new(0);
    let now = || {
        reads.set(reads.get() + 1);
        SystemTime::UNIX_EPOCH
    };

    for (fixture, required) in [(&signed_in, &need[..]), (&bound, &[][..])] {
        let review = fixture
            .auth
            .service_review(&owner, &fixture.issuer, None, required, now)
            .await;
        assert!(matches!(review, Ok(None)));
        assert_eq!(reads.get(), 0);
    }
    let changed = bound
        .auth
        .service_review(&owner, &bound.issuer, Some(&wrong), &[], now)
        .await;
    assert!(matches!(changed, Err(KeyIssuerError::Unavailable(_))));
    assert_eq!(reads.get(), 1);
    let exact = bound
        .auth
        .service_review(&owner, &bound.issuer, Some(&selected), &[], now)
        .await;
    assert!(matches!(exact, Ok(None)));
    assert_eq!(reads.get(), 2);
    for fixture in [&signed_in, &bound] {
        assert!(fixture.calls.lock().unwrap().review_order.is_empty());
    }
}

#[tokio::test]
async fn review_reuses_one_listing_across_one_renewal() {
    let f = Fixture::new(vec![]).await;
    let mut access = f.fetch().await;
    access.tokens.access_token = SecretValue::new(access_token(&["mine"], &[], true, 1));
    let owner = request().subject;
    let row = f
        .auth
        .publish_access(&request(), None, access)
        .await
        .unwrap();
    let token = row.tokens.unwrap().access_token;
    let order = || std::mem::take(&mut f.calls.lock().unwrap().review_order);
    let need = ["repo", "model"].map(ServiceId::new);

    assert!(f
        .auth
        .review_handle_services(&owner, &f.issuer, &[])
        .await
        .is_none());
    let wrong = SecretValue::new(renewed_token());
    assert!(matches!(
        f.auth
            .missing_key_services(&owner, &f.issuer, &wrong, &[])
            .await,
        Err(KeyIssuerError::Unavailable(_))
    ));
    assert!(order().is_empty());
    assert!(f
        .auth
        .review_handle_services(&owner, &f.issuer, &need[..1])
        .await
        .is_none());
    assert_eq!(order(), ["connections"]);
    let inactive = [ServiceId::new("disabled")];
    assert!(f
        .auth
        .review_handle_services(&owner, &f.issuer, &inactive)
        .await
        .is_none());
    assert_eq!(order(), ["connections"]);
    assert!(
        matches!(f.auth.missing_key_services(&owner, &f.issuer, &token, &inactive).await,
        Err(KeyIssuerError::ServiceNotGranted(id)) if id == inactive[0])
    );
    assert_eq!(order(), ["connections"]);

    // Swapping the grant changes the missing name from model to repo.
    f.calls.lock().unwrap().renewed = Some(access_token(&["first"], &[], true, 2));
    let response = f
        .auth
        .review_handle_services(&owner, &f.issuer, &need)
        .await
        .unwrap();
    assert_eq!(order(), ["connections", "renew"]);
    let (status, body) = read_response(response).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["services"], json!(["repo"]));
    assert_eq!(
        body["consent_url"],
        "https://issuer.example.test/oauth-consent?app=client&service=repo"
    );

    f.calls.lock().unwrap().renewed = Some(access_token(&["first", "mine"], &[], true, 3));
    assert!(f
        .auth
        .review_handle_services(&owner, &f.issuer, &need)
        .await
        .is_none());
    assert_eq!(order(), ["connections", "renew"]);
    assert!(f
        .auth
        .review_handle_services(&owner, &f.issuer, &need)
        .await
        .is_none());
    assert_eq!(order(), ["connections"]);

    f.calls.lock().unwrap().end_handle = true;
    let response = f
        .auth
        .review_handle_services(&owner, &f.issuer, &[ServiceId::new("tools")])
        .await
        .unwrap();
    assert_eq!(order(), ["connections", "renew"]);
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}

struct HeldReader(tokio::sync::Notify);

#[async_trait::async_trait]
impl ServiceReview for HeldReader {
    async fn slugs(&self, owner: &SubjectId, _: Target<'_>) -> Option<Vec<ServiceId>> {
        assert_eq!(owner.as_str(), "owner");
        self.0.notify_one();
        std::future::pending().await
    }

    async fn refusal(&self, _: &SubjectId, _: Target<'_>) -> Option<Response> {
        panic!("guidance must not enter admission")
    }
}

#[tokio::test]
async fn guidance_is_consumed_before_the_first_service_read() {
    let f = Fixture::new(vec![(
        409,
        json!({"error":"consent_required","consent_url":LINK}).to_string(),
    )])
    .await;
    let mut call = matched("POST", "/api/v1/agents", "waiting").await;
    call.acquire(
        &f.auth,
        &request(),
        "owner",
        None,
        Caller::Person,
        Evidence::Identity("fixture"),
    )
    .await;
    call.refusal = Some(
        Response::builder()
            .status(StatusCode::FORBIDDEN)
            .body(Body::empty())
            .unwrap(),
    );
    let reader = Arc::new(HeldReader(tokio::sync::Notify::new()));
    let mut req = review_request("/api/v1/agents", r#"{"name":"Agent"}"#).await;
    req.extensions_mut()
        .insert::<Arc<dyn ServiceReview>>(reader.clone());
    tokio::select! {
        _ = reader.0.notified() => {}
        _ = call.take_refusal(&f.auth, &mut req) => panic!("the service read did not run first"),
        _ = tokio::time::sleep(Duration::from_secs(3)) => panic!("service read did not start"),
    }
    let mut again = review_request("/api/v1/agents", r#"{"name":"Agent"}"#).await;
    assert_eq!(
        call.take_refusal(&f.auth, &mut again)
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert!(call.take_refusal(&f.auth, &mut again).await.is_none());
    assert!(!call.refused());
}

#[test]
fn provider_text_is_checked_before_url_normalization() {
    assert!(fetch::consent_link(LINK));
    for raw in [
        format!(" {LINK}"),
        format!("\t{LINK}"),
        format!("{LINK}\u{7f}"),
    ] {
        assert!(reqwest::Url::parse(&raw).is_ok());
        assert!(super::super::services::parse_destination(&raw).is_none());
        assert!(!fetch::consent_link(&raw));
    }
}

#[test]
fn naming_services_preserves_the_original_non_service_query_fields() {
    let names = BTreeSet::from(["b".to_string(), "a".to_string()]);
    let base = "https://issuer.example.test/agree?service=old&app=x&keep=a&service=stale#here";
    assert_eq!(
        super::super::services::named_link(base, &names).as_deref(),
        Some("https://issuer.example.test/agree?app=x&keep=a&service=a&service=b#here")
    );
    for name in [" ", "two\nlines"] {
        assert!(
            super::super::services::named_link(base, &BTreeSet::from([name.to_owned()])).is_none()
        );
    }
}

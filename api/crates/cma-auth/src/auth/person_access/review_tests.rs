use super::*;
use crate::auth::keys::KeyIssuerError;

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

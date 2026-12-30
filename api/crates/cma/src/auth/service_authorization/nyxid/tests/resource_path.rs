use super::*;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};

#[tokio::test]
async fn consent_requires_the_canonical_proxy_resource_path() {
    let mut accepted_bad_resources = Vec::new();
    for (issuer, api_origin, browser_origin) in [
        (
            "https://staging-api.identity.example",
            "https://staging-api.identity.example",
            "https://staging.identity.example",
        ),
        (
            "https://issuer.identity.example",
            "https://api.identity.example",
            "https://login.identity.example",
        ),
    ] {
        let f = Fixture::with_origins(issuer, api_origin, browser_origin).await;
        for (slug, requested) in [("ornn-api", "ornn-api"), ("lean4human", GITHUB)] {
            let mut intent = f.intent();
            intent.issuer = Url::parse(issuer).unwrap().to_string();
            intent.required = [ServiceId::new(requested)].into();
            intent.requested = intent.required.clone();
            let path = format!("/api/v1/proxy/s/{slug}");
            let canonical = format!("{api_origin}{path}");
            let api_host = Url::parse(api_origin)
                .unwrap()
                .host_str()
                .unwrap()
                .to_owned();
            let resources = [
                ("canonical", canonical.clone()),
                ("browser origin", format!("{browser_origin}{path}")),
                ("redirect origin", format!("https://app.example{path}")),
                ("foreign origin", format!("https://other.example{path}")),
                ("different scheme", format!("http://{api_host}{path}")),
                ("different port", format!("https://{api_host}:8443{path}")),
                ("root", format!("{api_origin}/")),
                ("wrong prefix", format!("{api_origin}/proxy/s/{slug}")),
                (
                    "different slug",
                    format!("{api_origin}/api/v1/proxy/s/other"),
                ),
                ("trailing segment", format!("{canonical}/extra")),
                ("encoded separator", format!("{canonical}%2Fextra")),
                ("dot alias", format!("{api_origin}/api/v1/proxy/s/./{slug}")),
                (
                    "invalid resolved slug",
                    format!("{api_origin}/api/v1/proxy/s/nested/service"),
                ),
                ("userinfo", format!("https://person@{api_host}{path}")),
                ("query", format!("{canonical}?fixture=1")),
                ("fragment", format!("{canonical}#fixture")),
            ];
            for (case, resource) in resources {
                let mut row = service(GITHUB, slug);
                if case == "invalid resolved slug" {
                    row["slug"] = json!("nested/service");
                }
                row["resource_uri"] = json!(resource);
                *f.peer.services.lock().await = json!({"services":[row]});
                for status in [StatusCode::OK, StatusCode::FORBIDDEN] {
                    *f.peer.status.lock().await = status;
                    *f.peer.consents.lock().await = if status == StatusCode::OK {
                        json!({"consents":[grant(&[], None)]})
                    } else {
                        json!({"error":"forbidden","error_code":1002,"details":{
                            "reason":"credential_type_unsupported","credential_type":"oauth_client"
                        }})
                    };
                    let start = f
                        .authority()
                        .consent_url(&f.auth, &intent, "state", "challenge", None)
                        .await;
                    let mut verified = identity();
                    verified["iss"] = json!(issuer);
                    if status == StatusCode::OK {
                        *f.peer.consents.lock().await =
                            json!({"consents":[grant(&[GITHUB], None)]});
                    } else {
                        verified["scope"] = json!("openid proxy");
                        verified["resource"] = json!([resource]);
                        let claims = URL_SAFE_NO_PAD
                            .encode(json!({"allowed_service_ids":[GITHUB]}).to_string());
                        *f.peer.exchanged_access.lock().await =
                            format!("synthetic.{claims}.signature");
                    }
                    *f.peer.identity.lock().await = verified;
                    let callback = f
                        .authority()
                        .redeem(&f.auth, &intent, "code", &SecretValue::new("proof".into()))
                        .await;
                    if case == "canonical" {
                        let url = start.unwrap().unwrap();
                        assert_eq!(url.origin(), Url::parse(browser_origin).unwrap().origin());
                        assert!(url
                            .query_pairs()
                            .any(|(key, value)| key == "resource" && value == resource));
                        assert!(callback.unwrap().unwrap().missing.is_empty());
                    } else if !matches!(start, Err(StoreError::Unavailable(_)))
                        || !matches!(callback, Err(StoreError::Unavailable(_)))
                    {
                        accepted_bad_resources.push((issuer, slug, status, case));
                    }
                }
            }
        }
    }
    assert!(
        accepted_bad_resources.is_empty(),
        "accepted invalid proxy resources: {accepted_bad_resources:?}"
    );
}

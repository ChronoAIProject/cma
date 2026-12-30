//! The same personal assertion is used for a decision confirmed in chat.
use super::*;

impl Fixture {
    async fn decision(&self, action: &str, jti: &str, claims: Value) -> StatusCode {
        let at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let mut signed = json!({"sub":"owner","iss":"https://nyx.example",
            "aud":"https://cma.example/agent-manager","iat":at,"exp":at+60,"jti":jti,
            "nyx_service_id":"cma-service","permissions":["cma:sandbox:use"]});
        signed
            .as_object_mut()
            .unwrap()
            .extend(claims.as_object().unwrap().clone());
        let path = format!("{}/{}", self.path.strip_suffix("/approve").unwrap(), action);
        let body = if action == "approve" {
            json!({"services":["calendar"]})
        } else {
            json!({})
        };
        let req = Request::post(path)
            .header(HEADER, Signer::primary().token(&signed, "key-1"))
            .header("content-type", "application/json")
            .header("idempotency-key", action)
            .body(Body::from(body.to_string()))
            .unwrap();
        self.app.clone().oneshot(req).await.unwrap().status()
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn confirmed_person_can_approve_and_deny_with_optional_matching_owner() {
    for claims in [
        json!({"principal_kind":"person"}),
        json!({"principal_kind":"person","owner_sub":"owner"}),
    ] {
        for (action, phase) in [
            ("approve", AgentAccessPhase::Connecting),
            ("deny", AgentAccessPhase::Denied),
        ] {
            let f = fixture(action == "approve").await;
            assert_eq!(
                f.decision(action, "confirmed", claims.clone()).await,
                StatusCode::OK
            );
            let read = || f.requests.agent_access_request(&f.pending.id);
            let saved = read().await.unwrap().unwrap();
            assert_eq!(saved.phase, phase);
            assert_eq!(
                f.decision(action, "replay", claims.clone()).await,
                StatusCode::OK
            );
            assert_eq!(read().await.unwrap().unwrap(), saved);
            f.close().await;
        }
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn signed_agent_id_without_its_forwarded_key_cannot_approve() {
    // Owner custody and full key detail are available. Only the bearer is absent.
    let f = fixture(true).await;
    for extra in [json!({}), json!({"agent_id":"chat-agent"})] {
        let mut signed =
            json!({"principal_kind":"agent","owner_sub":"owner","api_key_id":"outside"});
        signed
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert_eq!(
            f.decision(
                "approve",
                if extra.get("agent_id").is_some() {
                    "chat"
                } else {
                    "ordinary"
                },
                signed
            )
            .await,
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(
        f.requests
            .agent_access_request(&f.pending.id)
            .await
            .unwrap()
            .unwrap(),
        f.pending
    );
    f.close().await;
}

use super::*;

impl Fixture {
    pub(super) fn grants(&self, fields: Value) {
        self.detail
            .lock()
            .unwrap()
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
    }

    async fn approve_scope(&self, services: &[&str]) -> StatusCode {
        let req = Request::post(self.path.as_str())
            .header("authorization", format!("Bearer {}{}", "nyx_", "direct"))
            .header("content-type", "application/json")
            .header("idempotency-key", "approve-scope")
            .body(Body::from(json!({"services":services}).to_string()))
            .unwrap();
        self.app.clone().oneshot(req).await.unwrap().status()
    }
}

const RESULT: &[&str] = &[
    "calendar",
    "chrono-llm-public",
    "original-service",
    "ornn-api",
];

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn direct_key_covers_cma_and_the_stored_proposal_and_rechecks_coverage_on_replay() {
    let f = make_fixture(true, true, "calendar").await;
    let read = || f.requests.agent_access_request(&f.pending.id);
    for ids in [json!(["cma-route"]), json!(["calendar-route"])] {
        f.grants(json!({"allowed_service_ids":ids}));
        assert_eq!(f.approve_scope(RESULT).await, StatusCode::FORBIDDEN);
    }
    for nodes in [json!(["cma-node"]), json!(["route-node"])] {
        f.grants(
            json!({"allowed_service_ids":["cma-route","calendar-route"],"allowed_node_ids":nodes}),
        );
        assert_eq!(f.approve_scope(RESULT).await, StatusCode::FORBIDDEN);
    }
    f.grants(json!({"allowed_node_ids":["cma-node","route-node"]}));
    for incomplete in [&RESULT[..1], &RESULT[1..]] {
        assert_eq!(f.approve_scope(incomplete).await, StatusCode::BAD_REQUEST);
    }
    assert_eq!(read().await.unwrap().unwrap(), f.pending);
    assert_eq!(f.approve_scope(RESULT).await, StatusCode::OK);
    let saved = read().await.unwrap().unwrap();
    assert_eq!(saved.phase, AgentAccessPhase::Connecting);
    assert_eq!(f.approve_scope(RESULT).await, StatusCode::OK);
    assert_eq!(read().await.unwrap().unwrap(), saved);
    f.grants(json!({"state_version":4}));
    assert_eq!(f.approve_scope(RESULT).await, StatusCode::OK);
    f.grants(json!({"allowed_service_ids":["cma-route"]}));
    assert_eq!(f.approve_scope(RESULT).await, StatusCode::FORBIDDEN);
    assert_eq!(read().await.unwrap().unwrap(), saved);
    f.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn direct_approval_honors_wildcards_and_only_confirmed_automatic_connections() {
    for grants in [
        json!({"allow_all_services":true,"allow_all_nodes":true,"allowed_service_ids":[],"allowed_node_ids":[]}),
        json!({"allow_auto_connected_services":true}),
        json!({"allow_auto_connected_services":true,"allowed_service_ids":["cma-route"]}),
    ] {
        let f = make_fixture(true, true, "calendar").await;
        f.grants(grants);
        assert_eq!(f.approve_scope(RESULT).await, StatusCode::OK);
        f.close().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn direct_approval_checks_a_proposed_service_even_when_already_in_the_sandbox() {
    let f = make_fixture(true, true, "original-service").await;
    let scope = &RESULT[1..];
    f.grants(json!({"allow_auto_connected_services":true}));
    assert_eq!(f.approve_scope(scope).await, StatusCode::FORBIDDEN);
    f.grants(json!({"allowed_service_ids":["cma-route","existing"]}));
    assert_eq!(f.approve_scope(scope).await, StatusCode::OK);
    f.close().await;
}

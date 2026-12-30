use cma_conversation_domain::agent_browser_control::{
    BrowserControlState, BrowserControlStatus, BrowserControlView,
};
use serde_json::json;

#[test]
fn browser_view_flattens_the_existing_control_status() {
    let view = BrowserControlView {
        agent_id: "agent-sample".into(),
        runtime_incarnation: "runtime-sample".into(),
        context_id: "browser-sample".into(),
        control: BrowserControlStatus {
            state: BrowserControlState::Agent,
            revision: 3,
            client_id: None,
            lease_token: None,
            expires_at: None,
            lease_duration_ms: 1200,
            operation_id: None,
            operation_revision: None,
            audit: Vec::new(),
            audit_truncated_before: None,
        },
    };

    assert_eq!(
        serde_json::to_value(view).unwrap(),
        json!({
            "agent_id": "agent-sample",
            "runtime_incarnation": "runtime-sample",
            "context_id": "browser-sample",
            "state": "agent",
            "revision": 3,
            "client_id": null,
            "lease_token": null,
            "expires_at": null,
            "lease_duration_ms": 1200,
            "operation_id": null,
            "operation_revision": null,
            "audit": [],
            "audit_truncated_before": null,
        })
    );
}

use cma_runtime_wire::agent::PermissionLevel;
use cma_sandbox_adapter::{
    codex_hosted_runtime::codex_already_initialized_error,
    codex_hosted_runtime_policy::codex_hosted_open,
};

#[test]
fn codex_hosted_runtime_boundaries() {
    for own in [false, true] {
        assert_eq!(
            codex_hosted_open(PermissionLevel::Guarded, own),
            ("read-only", own),
        );
        assert_eq!(
            codex_hosted_open(PermissionLevel::Autonomous, own),
            ("agent-full-access", own),
        );
    }
    assert_eq!(
        codex_already_initialized_error(),
        serde_json::json!({
            "code": -32603,
            "message": "Internal error",
            "data": { "details": "Already initialized" },
        }),
    );
}

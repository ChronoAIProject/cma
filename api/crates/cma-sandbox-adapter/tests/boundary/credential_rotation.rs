use std::{cell::RefCell, future::ready};

use cma_runtime_wire::{
    github_repository_scope::{GithubRepositoryScope, GithubRepositoryScopeNeed},
    runtime::{GithubCredentialRoute, RuntimeCredential},
    runtime_status::RuntimeStatus,
    wire::{
        v4::{
            CredentialPlan, RotateCredentialPayload, RotateCredentialReceipt,
            RotateCredentialRequest, RotateCredentialResponse,
        },
        FencedReceipt, FencedRequest,
    },
};
use cma_sandbox_adapter::credential_rotation::rotate_credential_exact;
use serde_json::json;

fn request(route: Option<bool>) -> RotateCredentialRequest {
    FencedRequest::new(
        4,
        RotateCredentialPayload {
            rt_op_id: "operation".into(),
            credential: CredentialPlan {
                value: RuntimeCredential::new("fixture-only"),
                custody_generation: Some(12),
                github_route: route.map(|repository| GithubCredentialRoute {
                    service_id: "fixture-service".into(),
                    catalog_id: "fixture-catalog".into(),
                    other_services: Vec::new(),
                    repository_scope: repository.then(|| GithubRepositoryScope {
                        repository: "fixture/repository".into(),
                        required_scope: GithubRepositoryScopeNeed::Repo,
                        manage_url: "https://example.invalid/manage".into(),
                    }),
                }),
            },
        },
    )
}

fn status(exact: bool, repository: bool) -> RuntimeStatus {
    serde_json::from_value(json!({
        "sandbox_id": "fixture", "generation": 2, "home_identity": "home", "boot_id": "boot",
        "installation_ready": true, "credential_ready": true, "restore_pending": false,
        "agent_processes": 0, "exact_github_credential_route": exact,
        "github_repository_scope": repository,
    }))
    .unwrap()
}

fn response(fence: u64, operation: &str, installed: bool) -> RotateCredentialResponse {
    FencedReceipt::new(
        fence,
        RotateCredentialReceipt {
            rt_op_id: operation.into(),
            installed,
        },
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Failure {
    Verification,
    Unsupported(&'static str),
    Rejected(&'static str),
}

#[tokio::test]
async fn credential_rotation_keeps_effect_order_and_refusals() {
    let unsupported = Failure::Unsupported("runtime cannot enforce the bound credential route");
    let mismatch =
        Failure::Rejected("runtime receipt changed mutation authority or operation identity");
    let missing = Failure::Rejected("runtime did not install the bound credential");
    for (verify, route, capabilities, reply, expected, calls) in [
        (
            false,
            Some(true),
            (true, true),
            (4, "operation", true),
            Err(Failure::Verification),
            &["verify"][..],
        ),
        (
            true,
            Some(false),
            (false, true),
            (4, "operation", true),
            Err(unsupported),
            &["verify", "status"][..],
        ),
        (
            true,
            Some(true),
            (true, false),
            (4, "operation", true),
            Err(unsupported),
            &["verify", "status"][..],
        ),
        (
            true,
            Some(false),
            (true, false),
            (4, "operation", true),
            Ok(()),
            &["verify", "status", "rotate"][..],
        ),
        (
            true,
            None,
            (false, false),
            (3, "operation", false),
            Err(mismatch),
            &["verify", "rotate"][..],
        ),
        (
            true,
            None,
            (false, false),
            (4, "other", true),
            Err(mismatch),
            &["verify", "rotate"][..],
        ),
        (
            true,
            None,
            (false, false),
            (4, "operation", false),
            Err(missing),
            &["verify", "rotate"][..],
        ),
        (
            true,
            None,
            (false, false),
            (4, "operation", true),
            Ok(()),
            &["verify", "rotate"][..],
        ),
        (
            true,
            Some(true),
            (true, true),
            (4, "operation", true),
            Ok(()),
            &["verify", "status", "rotate"][..],
        ),
    ] {
        let request = request(route);
        let sent = RefCell::new(Vec::new());
        let result = rotate_credential_exact(
            &request,
            async {
                sent.borrow_mut().push("verify");
                verify.then_some(()).ok_or(Failure::Verification)
            },
            || {
                sent.borrow_mut().push("status");
                ready(Ok(status(capabilities.0, capabilities.1)))
            },
            || {
                sent.borrow_mut().push("rotate");
                ready(Ok(response(reply.0, reply.1, reply.2)))
            },
            Failure::Unsupported,
            Failure::Rejected,
        )
        .await;
        assert_eq!(
            result.map(|returned| assert_eq!(returned, response(reply.0, reply.1, reply.2))),
            expected
        );
        assert_eq!(sent.into_inner(), calls);
    }
}

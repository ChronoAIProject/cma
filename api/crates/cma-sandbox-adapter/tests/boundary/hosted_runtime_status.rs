use cma_runtime_wire::prepared_agent_status::{PreparedAgentStatus, PreparedAgentStatusRequest};
use cma_runtime_wire::runtime_failure::WireValueError;
use cma_runtime_wire::runtime_status::RuntimeStatus;
use cma_runtime_wire::wire::{RequestFrame, ResponseFrame};
use cma_sandbox_adapter::hosted_runtime_status::{
    inspect_prepared_agent_status, inspect_status_with_state, RuntimeStatusRefusal,
    RuntimeStatusTarget,
};
use serde_json::json;
use std::sync::Mutex;

#[derive(Debug, PartialEq, Eq)]
enum FixtureError {
    Refusal(RuntimeStatusRefusal),
    Wire(String),
    Superseded,
}

impl From<WireValueError> for FixtureError {
    fn from(error: WireValueError) -> Self {
        Self::Wire(error.to_string())
    }
}

fn runtime_status() -> RuntimeStatus {
    serde_json::from_value(json!({
        "sandbox_id": "sandbox", "generation": 7, "home_identity": "a".repeat(43),
        "boot_id": "b".repeat(32), "installation_ready": true,
        "credential_ready": true, "restore_pending": false, "agent_processes": 0
    }))
    .unwrap()
}

#[tokio::test]
async fn ordinary_status_checks_only_its_home_and_reply() {
    let calls = Mutex::new(Vec::new());
    let state = "current";
    let home = "expected-home";
    let drive = async |exact: bool, has_home: bool, fail_second_recheck: bool| {
        calls.lock().unwrap().clear();
        inspect_status_with_state(
            &state,
            RuntimeStatusTarget {
                sandbox: "sandbox",
                generation: 7,
                home: has_home.then_some(&home),
            },
            exact,
            &(&calls, home, state, fail_second_recheck),
            |(calls, home, _, _), retained| {
                Box::pin(async move {
                    assert_eq!(retained, home);
                    calls.lock().unwrap().push("verify_home");
                    Ok(())
                })
            },
            |retained| {
                assert_eq!(retained, &home);
                calls.lock().unwrap().push("home_identity");
                Ok("a".repeat(43))
            },
            |(calls, _, state, fail_second_recheck), retained| {
                Box::pin(async move {
                    assert_eq!(retained, state);
                    let mut calls = calls.lock().unwrap();
                    let second = calls.contains(&"exchange");
                    calls.push("recheck");
                    if second && *fail_second_recheck {
                        Err(FixtureError::Superseded)
                    } else {
                        Ok(())
                    }
                })
            },
            |request| async {
                let RequestFrame::RuntimeStatus(request) = request else {
                    panic!("runtime status request");
                };
                assert_eq!(request.sandbox_id, "sandbox");
                assert_eq!(request.generation, 7);
                assert_eq!(request.home_identity, "a".repeat(43));
                calls.lock().unwrap().push("exchange");
                Ok(ResponseFrame::RuntimeStatus(runtime_status()))
            },
            FixtureError::Refusal,
        )
        .await
    };
    assert_eq!(
        drive(false, false, false).await,
        Err(FixtureError::Refusal(RuntimeStatusRefusal::MissingHome))
    );
    assert!(calls.lock().unwrap().is_empty());
    assert_eq!(drive(false, true, false).await, Ok(runtime_status()));
    assert_eq!(
        *calls.lock().unwrap(),
        ["verify_home", "home_identity", "exchange"]
    );
    assert_eq!(drive(true, true, true).await, Err(FixtureError::Superseded));
    assert_eq!(
        *calls.lock().unwrap(),
        [
            "verify_home",
            "recheck",
            "home_identity",
            "exchange",
            "recheck"
        ]
    );
}

#[tokio::test]
async fn prepared_status_retains_request_scope_and_effect_order() {
    let calls = Mutex::new(Vec::new());
    let mut request: PreparedAgentStatusRequest = serde_json::from_value(json!({
        "sandbox_id": "sandbox", "generation": 7, "home_identity": "a".repeat(43),
        "boot_id": "b".repeat(32), "workspace_id": "workspace", "slot": "agent-1",
        "open_rt_op_id": "c".repeat(64), "conversation_id": "chat", "authority_fence": 11
    }))
    .unwrap();
    let reply: PreparedAgentStatus =
        serde_json::from_value(serde_json::to_value(&request).unwrap()).unwrap();
    let drive = async |request: &PreparedAgentStatusRequest, reply: PreparedAgentStatus| {
        calls.lock().unwrap().clear();
        inspect_prepared_agent_status(
            request,
            async {
                calls.lock().unwrap().push("state");
                Ok(("sandbox", 7, "expected-home"))
            },
            |state| RuntimeStatusTarget {
                sandbox: state.0,
                generation: state.1,
                home: Some(&state.2),
            },
            |home| {
                assert_eq!(home, &"expected-home");
                calls.lock().unwrap().push("home_identity");
                Ok("a".repeat(43))
            },
            &calls,
            |calls, home| {
                Box::pin(async move {
                    assert_eq!(home, &"expected-home");
                    calls.lock().unwrap().push("verify_home");
                    Ok(())
                })
            },
            |calls, _| {
                Box::pin(async move {
                    calls.lock().unwrap().push("recheck");
                    Ok(())
                })
            },
            |frame| async {
                let RequestFrame::PreparedAgentStatus(observed) = frame else {
                    panic!("prepared Agent status request");
                };
                assert_eq!(&observed, request);
                calls.lock().unwrap().push("exchange");
                Ok(ResponseFrame::PreparedAgentStatus(reply))
            },
            FixtureError::Refusal,
        )
        .await
    };
    request.generation = 0;
    assert!(matches!(
        drive(&request, reply.clone()).await,
        Err(FixtureError::Wire(_))
    ));
    assert!(calls.lock().unwrap().is_empty());
    request.generation = 8;
    assert_eq!(
        drive(&request, reply.clone()).await,
        Err(FixtureError::Refusal(RuntimeStatusRefusal::ChangedTarget))
    );
    assert_eq!(*calls.lock().unwrap(), ["state"]);
    request.generation = 7;
    request.home_identity = "d".repeat(43);
    assert_eq!(
        drive(&request, reply.clone()).await,
        Err(FixtureError::Refusal(RuntimeStatusRefusal::ChangedTarget))
    );
    assert_eq!(*calls.lock().unwrap(), ["state", "home_identity"]);
    request.home_identity = "a".repeat(43);
    let mut mismatch = reply.clone();
    mismatch.boot_id = "d".repeat(32);
    assert!(matches!(
        drive(&request, mismatch).await,
        Err(FixtureError::Wire(_))
    ));
    assert_eq!(
        *calls.lock().unwrap(),
        [
            "state",
            "home_identity",
            "verify_home",
            "recheck",
            "exchange"
        ]
    );
    assert_eq!(drive(&request, reply.clone()).await, Ok(reply));
    assert_eq!(
        *calls.lock().unwrap(),
        [
            "state",
            "home_identity",
            "verify_home",
            "recheck",
            "exchange",
            "recheck"
        ]
    );
}

#[test]
fn adopted_state_admits_only_exact_runtime_and_home() {
    use cma_sandbox_adapter::runtime_status_policy::{
        adopted_runtime_matches, AdoptedRuntimeFields,
    };
    use cma_sandbox_contract::native_authority::ClaimField::{Absent, Count, Present, Text};

    let state = AdoptedRuntimeFields {
        own_credential: false,
        home_directory: "/home/fixture",
        sandbox: "sandbox",
        generation: 7,
        image: "image",
        spec: "spec",
        contract: "contract",
    };
    let home = [
        Present,
        Text("fixture"),
        Count(2),
        Text("first"),
        Text("second"),
    ];
    let changed = [
        Present,
        Text("fixture"),
        Count(2),
        Text("second"),
        Text("first"),
    ];
    assert!(!adopted_runtime_matches((state, &home), None));
    assert!(adopted_runtime_matches(
        (state, &home),
        Some((state, &home))
    ));
    assert!(!adopted_runtime_matches(
        (state, &home),
        Some((state, &changed))
    ));
    assert!(!adopted_runtime_matches(
        (state, &home),
        Some((state, &[Absent]))
    ));
    let successor = AdoptedRuntimeFields {
        generation: 8,
        ..state
    };
    assert!(!adopted_runtime_matches(
        (state, &home),
        Some((successor, &home))
    ));
}

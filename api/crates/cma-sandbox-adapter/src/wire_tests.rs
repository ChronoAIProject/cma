use super::*;
use crate::{AdapterError, ResourceReading, RuntimeCredential};
use serde_json::json;

#[path = "wire/frame_literal_tests.rs"]
mod frame_literals;
#[path = "wire/receiver_literal_tests.rs"]
mod receiver_literals;

#[track_caller]
fn assert_json<T: Serialize + serde::de::DeserializeOwned + std::fmt::Debug + Eq>(
    value: T,
    literal: &str,
) {
    assert_eq!(serde_json::to_string(&value).unwrap(), literal);
    assert_eq!(serde_json::from_str::<T>(literal).unwrap(), value);
}

#[test]
fn legacy_lifecycle_tags_are_absent_from_the_control_protocol() {
    for tag in [
        "install",
        "credential",
        "credential_for_receiver",
        "bootstrap_restore",
        "prepare_workspace",
        "recover_workspace_prepare",
        "workspace_setup",
        "workspace_removal_support",
        "reconcile_workspace_removal",
        "remove_workspace",
        "prepare_agent_resources",
        "add_worktree",
        "remove_worktree",
        "materialize_agent_home",
        "install_agent_skill",
        "remove_agent_home",
        "open_agent",
        "close_agent",
        "prove_agent_process_closed",
        "close_confirmed_agent_open",
        "fence_agent_restart",
        "capture_agent",
        "checkpoint",
        "checkpoint_for_teardown",
        "resume_checkpoint_writers",
        "restore",
    ] {
        let body = json!({"t": tag});
        let request = serde_json::from_value::<RequestFrame>(body.clone()).unwrap_err();
        let response = serde_json::from_value::<ResponseFrame>(body.clone()).unwrap_err();
        let fenced_request =
            serde_json::from_value::<v4::ControlRequest>(body.clone()).unwrap_err();
        let fenced_response = serde_json::from_value::<v4::ControlResponse>(body).unwrap_err();
        let unknown = format!("unknown variant `{tag}`");
        for error in [request, response, fenced_request, fenced_response] {
            assert!(error.to_string().starts_with(&unknown), "{error}");
        }
    }
}

macro_rules! route_pins {
    ($($name:ident => $literal:literal),+ $(,)?) => {
        &[$((stringify!($name), $name, $literal)),+]
    };
}

const V4_ROUTES: &[(&str, &str, &str)] = {
    use crate::owner_protocol::*;
    use v4::*;

    route_pins! {
        BOOTSTRAP_RUNTIME_PATH => "/runtime/bootstrap",
        BOOTSTRAP_PREPARED_RUNTIME_PATH => "/runtime/bootstrap/prepared",
        INITIALIZE_WORKSPACE_PATH => "/runtime/workspaces/initialize",
        REMOVE_WORKSPACE_PATH => "/runtime/workspaces/remove",
        OPEN_AGENT_COMPLETE_PATH => "/runtime/agents/open-complete",
        OPEN_AGENT_NOTICE_PATH => "/runtime/agents/open-notice",
        PURGE_AGENT_SLOT_PATH => "/runtime/agents/{slot}/purge",
        RESTORE_AND_REOPEN_BATCH_PATH => "/runtime/restore-reopen-batch",
        SANDBOX_OWNER_CHALLENGE_PATH => "/runtime/manager-ownership/challenge",
        SANDBOX_OWNER_CONFIRM_PATH => "/runtime/manager-ownership/confirm",
        SANDBOX_OWNER_WATERMARK_PATH => "/runtime/manager-ownership/watermark",
        SANDBOX_OWNER_REVOKE_PATH => "/runtime/manager-ownership/revoke",
    }
};

#[test]
fn v4_route_constants_match_literals() {
    for &(name, path, literal) in V4_ROUTES {
        assert_eq!(path, literal, "{name}");
    }
}

#[test]
fn every_v4_path_constant_has_a_literal_pin() {
    // Rust cannot enumerate module constants. Compare declaration names so
    // even a new alias for an existing path needs an explicit pin.
    let mut declared: Vec<_> = [
        include_str!("wire/v4.rs"),
        include_str!("wire/v4/agent_open.rs"),
        include_str!("owner_protocol.rs"),
        include_str!("../../cma-runtime-wire/src/wire/v4.rs"),
        include_str!("../../cma-runtime-wire/src/wire/v4/agent_open.rs"),
        include_str!("../../cma-runtime-wire/src/owner_protocol.rs"),
    ]
    .into_iter()
    .flat_map(str::lines)
    .filter_map(|line| {
        let (_, declaration) = line.split_once("const ")?;
        let (name, _) = declaration.split_once(':')?;
        let name = name.trim();
        name.ends_with("_PATH").then_some(name)
    })
    .collect();
    let mut pinned: Vec<_> = V4_ROUTES.iter().map(|&(name, _, _)| name).collect();
    declared.sort_unstable();
    pinned.sort_unstable();
    assert_eq!(declared, pinned);
}

#[test]
fn v4_stale_refusal_requires_the_exact_conflict_status_and_body() {
    use http::StatusCode;
    let body = br#"{"code":"stale_fence","current_fence":13}"#;
    let expected = AdapterError::StaleFence { current_fence: 13 };
    assert_eq!(
        AdapterError::from_v4_conflict(StatusCode::CONFLICT, body),
        Some(expected.clone())
    );
    assert_eq!(expected.clone().context("bootstrap"), expected);
    assert!(!expected.is_runtime_loss());
    assert_eq!(
        AdapterError::from_v4_conflict(StatusCode::BAD_REQUEST, body),
        None
    );
    for body in [
        json!({"code":"operation_identity_conflict","current_fence":13}),
        json!({"code":"stale_fence","current_fence":"13"}),
        json!({"code":"stale_fence","current_fence":13,"detail":"extra"}),
        json!({"code":"stale_fence"}),
    ] {
        let encoded = serde_json::to_vec(&body).unwrap();
        assert_eq!(
            AdapterError::from_v4_conflict(StatusCode::CONFLICT, &encoded),
            None
        );
    }
}

#[test]
fn credential_debug_is_redacted_while_the_wire_retains_its_value() {
    let plan = v4::CredentialPlan {
        value: RuntimeCredential::new("synthetic-redaction-value"),
        custody_generation: Some(4),
        github_route: None,
    };
    assert!(!format!("{plan:?}").contains("synthetic-redaction-value"));
    let json = serde_json::to_value(plan).expect("serializes");
    assert_eq!(json["value"], "synthetic-redaction-value");
    assert_eq!(json["custody_generation"], 4);
}

#[test]
fn resource_control_request_and_failure_stay_typed() {
    let request = RequestFrame::Resources;
    let json = serde_json::to_value(&request).unwrap();
    assert_eq!(json, json!({"t":"resources"}));
    assert_eq!(
        serde_json::from_value::<RequestFrame>(json).unwrap(),
        request
    );
    assert!(serde_json::from_str::<RequestFrame>(r#"{"t":"unknown"}"#).is_err());

    let reply = ResponseFrame::Failure(WireFailure {
        operation: WireOperation::Resources,
        code: "unavailable".into(),
        detail: "resource observation unavailable".into(),
        retryable: true,
    });
    let json = serde_json::to_value(&reply).unwrap();
    assert_eq!(
        serde_json::from_value::<ResponseFrame>(json).unwrap(),
        reply
    );
}

#[test]
fn resources_keep_the_existing_supervisor_field_names_and_omit_absences() {
    let json = serde_json::to_value(ResponseFrame::Resources(ResourceReading {
        uptime_ms: 42,
        cpu_usage_usec: Some(7),
        ..ResourceReading::default()
    }))
    .expect("resource reply serializes");

    assert_eq!(json["t"], "resources");
    assert_eq!(json["uptimeMs"], 42);
    assert_eq!(json["cpuUsageUsec"], 7);
    assert!(json.get("uptime_ms").is_none());
    assert!(json.get("cpu_usage_usec").is_none());
    assert!(json.get("memoryBytesUsed").is_none());
}

use std::{cell::RefCell, future::ready};

use cma_runtime_wire::{
    agent::{AgentSlot, RuntimeOptions},
    runtime_status::{ResourceReading, RuntimeStatus},
    wire::{
        v4::{MutationProvenance, RuntimeIdentity},
        FencedRequest, RequestFrame, ResponseFrame, WireFailure, WireOperation,
    },
};
use cma_sandbox_adapter::{
    exchange_policy::{exchange_reply_matches, mutation_receipt_matches, path_component},
    hosted_exchange::{
        exchange_control, inspect_mutation_receiver, received_operation, validate_options,
        verify_mutation_target, ExchangeRefusal, RetainedRuntime,
    },
};
use serde_json::json;

#[derive(Debug, PartialEq, Eq)]
enum Failure {
    Reported(WireFailure),
    Unexpected(WireOperation),
    Refused(ExchangeRefusal),
    HomeRead,
}

#[tokio::test]
async fn exchange_correlates_success_and_failure() {
    let exact = ResponseFrame::Resources(ResourceReading {
        uptime_ms: 12,
        ..Default::default()
    });
    let wrong = ResponseFrame::CacheSkillArchive {
        sha256: "digest".into(),
    };
    let failure = WireFailure {
        operation: WireOperation::Resources,
        code: "fixture_failure".into(),
        detail: "original diagnostic".into(),
        retryable: true,
    };
    for (response, expected) in [
        (exact.clone(), Ok(exact.clone())),
        (wrong, Err(Failure::Unexpected(WireOperation::Resources))),
        (
            ResponseFrame::Failure(failure.clone()),
            Err(Failure::Reported(failure.clone())),
        ),
        (
            ResponseFrame::Failure(WireFailure {
                operation: WireOperation::Browser,
                ..failure
            }),
            Err(Failure::Unexpected(WireOperation::Resources)),
        ),
    ] {
        let actual = exchange_control(
            RequestFrame::Resources,
            |request| {
                assert_eq!(request, RequestFrame::Resources);
                ready(Ok(response))
            },
            Failure::Reported,
            Failure::Unexpected,
        )
        .await;
        assert_eq!(actual, expected);
    }
    assert_eq!(received_operation(&exact), Some(WireOperation::Resources));
    // Exercise the real reply projection separately from the operation-tag matrix.
    let successful_replies = [
        (
            WireOperation::BrowserControl,
            json!({
                "t": "browser_control", "agent_id": "agent-1", "boot_id": "boot",
                "context_id": "context",
                "control": {
                    "state": "agent", "revision": 5, "lease_duration_ms": 15000,
                    "audit": []
                }
            }),
        ),
        (
            WireOperation::Browser,
            json!({
                "t": "browser", "agent_id": "agent-1", "boot_id": "boot",
                "observation": {
                    "state": "ready", "location": "Blank page", "observers": 0,
                    "captures": 0, "bytes": 0, "min_interval_ms": 1000,
                    "fresh_for_ms": 3000, "max_frame_bytes": 262144, "max_observers": 16
                }
            }),
        ),
        (
            WireOperation::UploadAgentAttachment,
            json!({
                "t": "upload_agent_attachment", "attachment_id": "item",
                "agent_id": "agent-1", "path": "note", "size_bytes": 1,
                "sha256": "a".repeat(64)
            }),
        ),
        (
            WireOperation::ListAgentFiles,
            json!({"t": "list_agent_files", "path": "", "entries": []}),
        ),
        (
            WireOperation::ReadAgentFile,
            json!({
                "t": "read_agent_file", "path": "note", "size_bytes": 1,
                "sha256": "a".repeat(64), "content_base64": "YQ=="
            }),
        ),
        (
            WireOperation::WriteAgentFile,
            json!({
                "t": "write_agent_file", "path": "note", "size_bytes": 1,
                "sha256": "a".repeat(64)
            }),
        ),
        (
            WireOperation::DeleteAgentFile,
            json!({"t": "delete_agent_file", "path": "note", "deleted": true}),
        ),
        (
            WireOperation::RenameAgentFile,
            json!({"t": "rename_agent_file", "path": "note", "new_path": "renamed"}),
        ),
        (
            WireOperation::CacheSkillArchive,
            json!({"t": "cache_skill_archive", "sha256": "a".repeat(64)}),
        ),
        (
            WireOperation::RuntimeStatus,
            json!({
                "t": "runtime_status", "sandbox_id": "sandbox", "generation": 2,
                "home_identity": "a".repeat(43), "boot_id": "b".repeat(32),
                "installation_ready": true, "credential_ready": true,
                "restore_pending": false, "agent_processes": 0
            }),
        ),
        (
            WireOperation::PreparedAgentStatus,
            json!({
                "t": "prepared_agent_status", "sandbox_id": "sandbox", "generation": 2,
                "home_identity": "a".repeat(43), "boot_id": "b".repeat(32),
                "workspace_id": "workspace", "slot": "agent-1",
                "open_rt_op_id": "c".repeat(64), "conversation_id": "chat", "authority_fence": 7
            }),
        ),
        (
            WireOperation::ToolProxyStatus,
            json!({
                "t": "tool_proxy_status", "boot_id": "b".repeat(32),
                "request": {
                    "sandbox_id": "sandbox", "generation": 2,
                    "endpoint": "https://example.test/", "credential_generation": 3
                }
            }),
        ),
        (
            WireOperation::Resources,
            json!({"t": "resources", "uptimeMs": 12}),
        ),
    ];
    for (expected, fixture) in successful_replies {
        let reply: ResponseFrame = serde_json::from_value(fixture)
            .unwrap_or_else(|error| panic!("invalid {expected:?} reply fixture: {error}"));
        assert_eq!(received_operation(&reply), Some(expected), "{reply:?}");

        let failure = ResponseFrame::Failure(WireFailure {
            operation: expected,
            code: "fixture_failure".into(),
            detail: "original diagnostic".into(),
            retryable: false,
        });
        assert_eq!(received_operation(&failure), Some(expected), "{failure:?}");
    }
    let operations = [
        WireOperation::BrowserControl,
        WireOperation::Browser,
        WireOperation::UploadAgentAttachment,
        WireOperation::ListAgentFiles,
        WireOperation::ReadAgentFile,
        WireOperation::WriteAgentFile,
        WireOperation::DeleteAgentFile,
        WireOperation::RenameAgentFile,
        WireOperation::CacheSkillArchive,
        WireOperation::RuntimeStatus,
        WireOperation::PreparedAgentStatus,
        WireOperation::ToolProxyStatus,
        WireOperation::Resources,
    ];
    for expected in operations {
        for observed in operations {
            assert_eq!(exchange_reply_matches(expected, Some(observed)), expected == observed);
        }
    }
}

fn mutation_request(origin: Option<u64>) -> FencedRequest<()> {
    match origin {
        None => FencedRequest::new(7, ()),
        Some(originating_fence) => FencedRequest::new_v4(
            7,
            (),
            MutationProvenance {
                originating_fence,
                runtime: RuntimeIdentity {
                    sandbox_id: "sandbox".into(),
                    generation: 4,
                    home_identity: "home".into(),
                    boot_id: "boot".into(),
                },
                workspace_id: None,
            },
        ),
    }
}

#[tokio::test]
async fn retained_target_checks_before_reading_home() {
    use ExchangeRefusal::*;
    let revoked = || Err(Failure::Refused(AccessRevoked));
    let original = ("sandbox", 4, Some("home"));
    for (origin, state, expected, operations) in [
        (
            None,
            original,
            Err(Failure::Refused(MissingProvenance)),
            &[][..],
        ),
        (
            Some(0),
            original,
            Err(Failure::Refused(InvalidAuthority)),
            &[][..],
        ),
        (
            Some(8),
            original,
            Err(Failure::Refused(InvalidAuthority)),
            &[][..],
        ),
        (
            Some(7),
            ("other", 4, Some("unreadable")),
            revoked(),
            &["state"][..],
        ),
        (
            Some(7),
            ("sandbox", 3, Some("unreadable")),
            revoked(),
            &["state"][..],
        ),
        (Some(7), ("sandbox", 4, None), Ok(()), &["state"][..]),
        (
            Some(7),
            ("sandbox", 4, Some("other")),
            revoked(),
            &["state", "home"][..],
        ),
        (
            Some(7),
            ("sandbox", 4, Some("unreadable")),
            Err(Failure::HomeRead),
            &["state", "home"][..],
        ),
        (Some(7), original, Ok(()), &["state", "home"][..]),
    ] {
        let calls = RefCell::new(Vec::new());
        let request = mutation_request(origin);
        let actual = verify_mutation_target(
            &request,
            async {
                calls.borrow_mut().push("state");
                Ok(state)
            },
            |retained| RetainedRuntime {
                sandbox: retained.0,
                generation: retained.1,
                home: retained.2.as_ref(),
            },
            |home| {
                calls.borrow_mut().push("home");
                if *home == "unreadable" {
                    Err(Failure::HomeRead)
                } else {
                    Ok((*home).into())
                }
            },
            Failure::Refused,
        )
        .await;
        assert_eq!(actual.map(|returned| assert_eq!(returned, state)), expected);
        assert_eq!(calls.into_inner(), operations);
    }
}

#[tokio::test]
async fn live_receiver_checks_all_coordinates() {
    use ExchangeRefusal::*;
    for (origin, fields, expected) in [
        (
            None,
            ("sandbox", 4, "home", "boot"),
            Err(Failure::Refused(MissingProvenance)),
        ),
        (Some(0), ("sandbox", 4, "home", "boot"), Ok(())),
        (
            Some(7),
            ("other", 4, "home", "boot"),
            Err(Failure::Refused(AccessRevoked)),
        ),
        (
            Some(7),
            ("sandbox", 3, "home", "boot"),
            Err(Failure::Refused(AccessRevoked)),
        ),
        (
            Some(7),
            ("sandbox", 4, "other", "boot"),
            Err(Failure::Refused(AccessRevoked)),
        ),
        (
            Some(7),
            ("sandbox", 4, "home", "next"),
            Err(Failure::Refused(AccessRevoked)),
        ),
    ] {
        let status: RuntimeStatus = serde_json::from_value(json!({
            "sandbox_id": fields.0, "generation": fields.1, "home_identity": fields.2, "boot_id": fields.3,
            "installation_ready": true, "credential_ready": true, "restore_pending": false, "agent_processes": 0,
        })).unwrap();
        let mut called = false;
        let actual = inspect_mutation_receiver(
            &mutation_request(origin),
            async {
                called = true;
                Ok(status.clone())
            },
            Failure::Refused,
        )
        .await;
        assert_eq!(
            actual.map(|returned| assert_eq!(returned, status)),
            expected
        );
        assert_eq!(called, origin.is_some());
    }
}

#[tokio::test]
async fn options_keep_unicode_slots_and_absolute_paths() {
    use ExchangeRefusal::*;
    for (own, slot, working, home, expected) in [
        (false, "", "", "", Err(Failure::Refused(CredentialMode))),
        (
            true,
            "",
            "/work",
            "/home",
            Err(Failure::Refused(RequiredFields)),
        ),
        (
            true,
            "\u{2003}\t",
            "/work",
            "/home",
            Err(Failure::Refused(RequiredFields)),
        ),
        (
            true,
            "slot",
            "work",
            "/home",
            Err(Failure::Refused(RequiredFields)),
        ),
        (
            true,
            "slot",
            "/work",
            "home",
            Err(Failure::Refused(RequiredFields)),
        ),
        (true, "\u{2003}名", "/work", "/home", Ok(())),
    ] {
        let options = RuntimeOptions {
            own_credential: own,
            slot: AgentSlot::new(slot),
            working_directory: working.into(),
            home_directory: home.into(),
            ..Default::default()
        };
        assert_eq!(
            validate_options(&options, ready(Ok(true)), Failure::Refused).await,
            expected
        );
    }
}

#[test]
fn receipt_and_basename_keep_exact_boundaries() {
    assert!(mutation_receipt_matches((5, "op"), (5, "op")));
    assert!(!mutation_receipt_matches((5, "op"), (4, "op")));
    assert!(!mutation_receipt_matches((5, "op"), (5, "other")));
    assert!(path_component(b"a.b-_"));
    assert!(path_component(&[b'a'; 64]));
    for refused in [b"".as_slice(), b".a", b"a/b", "é".as_bytes(), &[b'a'; 65]] {
        assert!(!path_component(refused));
    }
}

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

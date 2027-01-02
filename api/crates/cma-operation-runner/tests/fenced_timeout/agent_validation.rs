use cma_operation_runner::fenced_timeout::agent_validation_rules::*;

#[test]
fn settings_keeps_exact_limits_and_first_refusal() {
    let model = "é".repeat(128);
    let prompt = "é".repeat(16 * 1024);
    assert_eq!(agent_settings_refusal(&model, Some(&prompt)), None);
    assert_eq!(agent_settings_refusal("agent model", Some("")), None);
    assert_eq!(
        agent_settings_refusal("model", Some(&(prompt + "x"))),
        Some(SettingsRefusal::SystemPrompt)
    );
    assert_eq!(
        agent_settings_refusal("model", Some("x\0y")),
        Some(SettingsRefusal::SystemPrompt)
    );
    for invalid in [
        "",
        " model",
        "model\u{2003}",
        "mo\u{85}del",
        &"é".repeat(129),
    ] {
        assert_eq!(
            agent_settings_refusal(invalid, Some("\0")),
            Some(SettingsRefusal::Model)
        );
    }
}

#[test]
fn failure_checks_text_before_reading_time() {
    use FailureCheck::*;
    assert_eq!(
        agent_operation_failure_step(Text {
            code: &"é".repeat(64),
            detail: &"x".repeat(4096)
        }),
        FailureStep::ReadTime
    );
    for (code, detail) in [
        ("\u{2003}", "failure"),
        ("failure", " "),
        (&"x".repeat(129), "detail"),
        ("failure", &"é".repeat(2049)),
    ] {
        assert_eq!(
            agent_operation_failure_step(Text { code, detail }),
            FailureStep::Refuse
        );
    }
    assert_eq!(
        agent_operation_failure_step(Time(None)),
        FailureStep::Refuse
    );
    assert_eq!(
        agent_operation_failure_step(Time(Some(0))),
        FailureStep::Accept
    );
}

#[test]
fn service_origin_accepts_only_the_original_bare_https_form() {
    let valid = ServiceOrigin {
        scheme: "https",
        host: Some("example.test"),
        username: "",
        password: None,
        path: "/",
        query: None,
        fragment: None,
    };
    for raw in ["https://example.test", "https://example.test:443/"] {
        assert!(agent_service_origin_valid(raw, Some(valid)));
    }
    assert!(!agent_service_origin_valid("broken", None));
    assert!(!agent_service_origin_valid(
        " https://example.test",
        Some(valid)
    ));
    assert!(!agent_service_origin_valid(&"x".repeat(2049), Some(valid)));
    for wrong in [
        ServiceOrigin {
            scheme: "http",
            ..valid
        },
        ServiceOrigin {
            host: None,
            ..valid
        },
        ServiceOrigin {
            username: "user",
            ..valid
        },
        ServiceOrigin {
            password: Some(""),
            ..valid
        },
        ServiceOrigin {
            path: "/path",
            ..valid
        },
        ServiceOrigin {
            query: Some(""),
            ..valid
        },
        ServiceOrigin {
            fragment: Some(""),
            ..valid
        },
    ] {
        assert!(!agent_service_origin_valid(
            "https://example.test",
            Some(wrong)
        ));
    }
}

#[test]
fn intent_keeps_each_retained_refusal() {
    use IntentCheck::*;
    let origin = "https://example.test";
    assert_eq!(
        agent_operation_intent_step(Refresh {
            revision: 0,
            origin: Some(origin)
        }),
        IntentStep::Refuse
    );
    assert_eq!(
        agent_operation_intent_step(Refresh {
            revision: 1,
            origin: Some(origin)
        }),
        IntentStep::ReadOrigin(origin)
    );
    for (check, expected) in [
        (
            Refresh {
                revision: 1,
                origin: None,
            },
            IntentStep::CheckRefreshContent,
        ),
        (RefreshOrigin(false), IntentStep::Refuse),
        (RefreshOrigin(true), IntentStep::CheckRefreshContent),
        (
            RefreshSettings {
                valid: true,
                directory: Some("/"),
            },
            IntentStep::Accept,
        ),
        (
            RefreshSettings {
                valid: true,
                directory: Some("relative"),
            },
            IntentStep::Refuse,
        ),
        (
            RefreshSettings {
                valid: true,
                directory: Some("/\0"),
            },
            IntentStep::Refuse,
        ),
        (
            RefreshSettings {
                valid: false,
                directory: None,
            },
            IntentStep::Refuse,
        ),
        (
            UpdateSettings {
                valid: true,
                has_previous: true,
            },
            IntentStep::ValidatePreviousSettings,
        ),
        (
            UpdateSettings {
                valid: false,
                has_previous: true,
            },
            IntentStep::Refuse,
        ),
        (
            UpdateSettings {
                valid: true,
                has_previous: false,
            },
            IntentStep::Accept,
        ),
        (PreviousSettings(false), IntentStep::Refuse),
        (PreviousSettings(true), IntentStep::Accept),
        (Interrupt, IntentStep::Accept),
        (Approval(" approval "), IntentStep::Accept),
        (Approval(" "), IntentStep::Refuse),
        (Approval("approval\u{9f}"), IntentStep::Refuse),
    ] {
        assert_eq!(agent_operation_intent_step(check), expected);
    }
    let digest = "a0".repeat(32);
    let guidance = "é".repeat(8 * 1024);
    let history = vec!["earlier".to_owned(); 8];
    let oversized_history = vec!["earlier".to_owned(); 9];
    let nul_history = ["earlier".to_owned(), "\0".to_owned()];
    let empty_item_history = ["earlier".to_owned(), String::new()];
    assert_eq!(
        agent_operation_intent_step(RefreshContent {
            receipt: &digest,
            guidance: &guidance,
            prior: &history,
        }),
        IntentStep::ValidateRefreshSettings
    );
    for (receipt, guidance, prior) in [
        ("bad", guidance.as_str(), history.as_slice()),
        (digest.as_str(), "", &[][..]),
        (digest.as_str(), "before\0after", &[][..]),
        (
            digest.as_str(),
            guidance.as_str(),
            oversized_history.as_slice(),
        ),
        (digest.as_str(), guidance.as_str(), nul_history.as_slice()),
        (
            digest.as_str(),
            guidance.as_str(),
            empty_item_history.as_slice(),
        ),
    ] {
        assert_eq!(
            agent_operation_intent_step(RefreshContent {
                receipt,
                guidance,
                prior
            }),
            IntentStep::Refuse
        );
    }
    assert_eq!(
        agent_operation_intent_step(Payload(&digest)),
        IntentStep::Accept
    );
    assert_eq!(
        agent_operation_intent_step(Payload(&"A".repeat(64))),
        IntentStep::Refuse
    );
}

#[test]
fn operation_requires_its_exact_delivery_shape() {
    use RecordCheck::*;
    for (check, expected) in [
        (
            Coordinates {
                sequence: 0,
                generation: 1,
                turn: 1,
            },
            RecordStep::RefuseRecord,
        ),
        (
            Coordinates {
                sequence: 1,
                generation: 0,
                turn: 1,
            },
            RecordStep::RefuseRecord,
        ),
        (
            Coordinates {
                sequence: 1,
                generation: 1,
                turn: 0,
            },
            RecordStep::RefuseRecord,
        ),
        (
            Coordinates {
                sequence: 1,
                generation: 1,
                turn: 1,
            },
            RecordStep::ReadDispatch,
        ),
        (Dispatch(None), RecordStep::RefuseRecord),
        (Dispatch(Some(0)), RecordStep::ReadWrite),
        (Write(None), RecordStep::ReadExecution),
        (Write(Some(None)), RecordStep::RefuseRecord),
        (Execution(Some(Some(0))), RecordStep::ReadFailed),
        (Execution(Some(None)), RecordStep::RefuseRecord),
        (Failed(None), RecordStep::ValidateFailure),
        (Failed(Some(None)), RecordStep::RefuseRecord),
        (Failure(Some(false)), RecordStep::RefuseRecord),
        (Failure(Some(true)), RecordStep::CheckDelivery),
    ] {
        assert_eq!(agent_operation_record_step(check), expected);
    }
    use cma_operation_runner::fenced_timeout::agent_validation_rules::Delivery as State;
    use RecordStep::{Accept, RefuseDelivery};
    for (state, accepted) in [
        (State::DispatchFenced, &[0][..]),
        (State::WriteConfirmed, &[8][..]),
        (State::ExecutionObserved, &[4, 12][..]),
        (State::PreWriteFailed, &[3][..]),
        (State::RecoveryRequired, &[3, 11][..]),
        (State::RuntimeLost, &[3, 11][..]),
    ] {
        for mask in 0..16 {
            let shape = Delivery {
                state,
                written: mask & 8 != 0,
                observed: mask & 4 != 0,
                failed: mask & 2 != 0,
                failure: mask & 1 != 0,
            };
            assert_eq!(
                agent_operation_record_step(shape),
                if accepted.contains(&mask) {
                    Accept
                } else {
                    RefuseDelivery
                }
            );
        }
    }
}

#[test]
fn queued_message_checks_content_digest_and_fence() {
    use QueuedMessageCheck::*;
    use QueuedMessageStep::*;
    let exact = "é".repeat(128 * 1024);
    let oversized = format!("{exact}x");
    for (check, expected) in [
        (
            Header {
                sequence: 1,
                content: &exact,
            },
            ReadDigest,
        ),
        (
            Header {
                sequence: 1,
                content: &oversized,
            },
            Refuse,
        ),
        (
            Header {
                sequence: 0,
                content: "text",
            },
            Refuse,
        ),
        (
            Header {
                sequence: 1,
                content: "\u{2003}",
            },
            Refuse,
        ),
        (
            Digest {
                stored: "first",
                computed: "first",
            },
            ReadAdmission,
        ),
        (
            Digest {
                stored: "first",
                computed: "second",
            },
            Refuse,
        ),
        (
            Admission {
                parsed: Some(0),
                has_fence: false,
            },
            CheckShape,
        ),
        (
            Admission {
                parsed: Some(0),
                has_fence: true,
            },
            ReadFence,
        ),
        (
            Admission {
                parsed: None,
                has_fence: true,
            },
            Refuse,
        ),
        (Fence(Some(0)), CheckShape),
        (Fence(None), Refuse),
    ] {
        assert_eq!(queued_agent_message_step(check), expected);
    }
    for state in [
        MessageState::Queued,
        MessageState::DispatchFenced,
        MessageState::Delivered,
        MessageState::RecoveryRequired,
    ] {
        let queued = matches!(state, MessageState::Queued);
        for has_fence in [false, true] {
            assert_eq!(
                queued_agent_message_step(Shape { state, has_fence }),
                if queued != has_fence { Accept } else { Refuse }
            );
        }
    }
}

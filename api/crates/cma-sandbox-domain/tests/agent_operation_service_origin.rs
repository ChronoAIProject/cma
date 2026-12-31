use cma_sandbox_domain::agent_operation::{AgentOperationIntent, AgentOperationRecord};
use cma_sandbox_domain::agent_setting_record::AgentSettings;
use cma_sandbox_domain::profiles::{PermissionLevel, ThinkingEffort};
use cma_sandbox_domain::SandboxModelError;

#[test]
fn service_origin_keeps_parsed_url_and_raw_spelling_rules() {
    let construct = |origin: &str| {
        AgentOperationRecord::new(
            1,
            2,
            3,
            AgentOperationIntent::RefreshContext {
                service_origin: Some(origin.into()),
                revision: 1,
                readiness_receipt: "a".repeat(64),
                guidance: "guidance".into(),
                previous_guidance: vec![],
                settings: AgentSettings {
                    model: "model".into(),
                    reasoning_effort: ThinkingEffort::Low,
                    permission_mode: PermissionLevel::Guarded,
                    system_prompt: None,
                },
                working_directory: None,
            },
            "2026-01-02T03:04:05Z".into(),
        )
    };

    let maximum = format!("https://example.com/{}", "./".repeat(1014));
    assert_eq!(maximum.len(), 2048);
    for origin in [
        "HTTPS://Example.COM",
        "https://example.com:444/",
        "https://example.com/./",
        maximum.as_str(),
    ] {
        let record = construct(origin).unwrap();
        assert!(
            matches!(record.intent, AgentOperationIntent::RefreshContext {
            service_origin: Some(retained), ..
        } if retained == origin)
        );
    }
    for origin in [
        "http://example.com",
        "https://name@example.com",
        "https://:pass@example.com",
        "https://example.com/path",
        "https://example.com/?",
        "https://example.com/#",
        " https://example.com",
        "https://example.com ",
        "not a URL",
    ] {
        assert_eq!(
            construct(origin),
            Err(SandboxModelError::invalid_value("agent.operation.intent")),
            "{origin:?}",
        );
    }
    assert_eq!(
        construct(&(maximum + ".")),
        Err(SandboxModelError::invalid_value("agent.operation.intent")),
    );
}

#[test]
fn refresh_context_preserves_guidance_and_directory_limits() {
    let construct = |guidance: String, earlier: Vec<String>, directory: Option<String>| {
        AgentOperationRecord::new(
            1,
            2,
            3,
            AgentOperationIntent::RefreshContext {
                service_origin: None,
                revision: 1,
                readiness_receipt: "a".repeat(64),
                guidance,
                previous_guidance: earlier,
                settings: AgentSettings {
                    model: "model".into(),
                    reasoning_effort: ThinkingEffort::Low,
                    permission_mode: PermissionLevel::Guarded,
                    system_prompt: None,
                },
                working_directory: directory,
            },
            "2026-01-02T03:04:05Z".into(),
        )
    };
    let maximum = "é".repeat(8_192);
    let invalid = Err(SandboxModelError::invalid_value("agent.operation.intent"));
    assert!(construct(maximum.clone(), vec![maximum.clone(); 8], Some("/".into())).is_ok());
    assert_eq!(construct(maximum.clone() + "a", vec![], None), invalid);
    assert_eq!(construct(String::new(), vec![], None), invalid);
    assert_eq!(construct("guidance\0".into(), vec![], None), invalid);
    assert_eq!(
        construct("guidance".into(), vec![maximum; 9], None),
        invalid
    );
    assert_eq!(
        construct("guidance".into(), vec!["old".into(), "bad\0".into()], None),
        invalid,
    );
    assert_eq!(
        construct("guidance".into(), vec![], Some("relative".into())),
        invalid
    );
    assert_eq!(
        construct("guidance".into(), vec![], Some("/a\0b".into())),
        invalid
    );
    let directory = format!("/{}", "a".repeat(4095));
    assert!(construct("guidance".into(), vec![], Some(directory.clone())).is_ok());
    assert_eq!(
        construct("guidance".into(), vec![], Some(directory + "b")),
        invalid
    );
}

#[test]
fn refresh_origin_requires_actual_parse_evidence() {
    let at = "2026-01-02T03:04:05Z";
    for (revision, origin, expected) in [
        (1, None, true),
        (1, Some("not a URL"), false),
        (1, Some("https://["), false),
        (1, Some("http://example.test/"), false),
        (1, Some("https://example.test/?extra"), false),
        (1, Some("https://example.test/"), true),
        (0, None, false),
        (0, Some("https://example.test/"), false),
        (0, Some("not a URL"), false),
    ] {
        let operation = AgentOperationIntent::RefreshContext {
            service_origin: origin.map(str::to_owned),
            revision,
            readiness_receipt: "a".repeat(64),
            guidance: "guidance".into(),
            previous_guidance: vec![],
            settings: AgentSettings {
                model: "model".into(),
                reasoning_effort: ThinkingEffort::Low,
                permission_mode: PermissionLevel::Guarded,
                system_prompt: None,
            },
            working_directory: None,
        };
        let result = AgentOperationRecord::new(1, 1, 1, operation, at.into());
        if expected {
            assert!(result.is_ok(), "{origin:?} at {revision}");
        } else {
            assert_eq!(
                result,
                Err(SandboxModelError::invalid_value("agent.operation.intent")),
                "{origin:?} at {revision}",
            );
        }
    }
}

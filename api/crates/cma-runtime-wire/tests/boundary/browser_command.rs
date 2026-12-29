use cma_runtime_wire::browser_control::{
    BrowserControlCommand as Command, BrowserControlRequest, BrowserInput,
};

fn request() -> BrowserControlRequest {
    serde_json::from_str(r#"{"sandbox_id":"s","runtime_generation":1,"boot_id":"b","agent_id":"a","context_id":null,"actor":"actor","client_id":"client","command":"status","operation_id":null,"expected_revision":null,"lease_token":null,"input":null}"#).unwrap()
}

#[test]
fn command_fields_enforce_all_presence_combinations() {
    let id = "00000000-0000-4000-8000-000000000001";
    for command in [
        Command::Status,
        Command::Acquire,
        Command::Input,
        Command::Renew,
        Command::Return,
    ] {
        for bits in 0..32 {
            let context = bits & 1 != 0;
            let operation = bits & 2 != 0;
            let revision = bits & 4 != 0;
            let token = bits & 8 != 0;
            let input = bits & 16 != 0;
            let observed = BrowserControlRequest {
                command,
                context_id: context.then(|| id.into()),
                operation_id: operation.then(|| id.into()),
                expected_revision: revision.then_some(0),
                lease_token: token.then(|| id.into()),
                input: input.then_some(BrowserInput::Click { x: 1279, y: 719 }),
                ..request()
            };
            let expected = match command {
                Command::Status => [0, 1, 2, 3].contains(&bits),
                Command::Acquire => [7, 15].contains(&bits),
                Command::Input => bits == 31,
                Command::Renew | Command::Return => bits == 15,
            };
            assert_eq!(observed.valid(), expected, "{command:?} {bits}");
        }
    }
}

#[test]
fn actor_and_client_keep_distinct_byte_limits() {
    let valid = request();
    assert!(valid.valid());
    for actor_len in [0, 1, 127, 128, 129] {
        let candidate = BrowserControlRequest {
            actor: "A".repeat(actor_len),
            ..valid.clone()
        };
        assert_eq!(candidate.valid(), [1, 127, 128].contains(&actor_len));
    }
    for client_len in [0, 1, 63, 64, 65] {
        let candidate = BrowserControlRequest {
            client_id: "x".repeat(client_len),
            ..valid.clone()
        };
        assert_eq!(candidate.valid(), [1, 63, 64].contains(&client_len));
    }
    for (value, expected) in [("A-0", true), ("_", false), ("é", false), ("x y", false)] {
        let candidate = BrowserControlRequest {
            client_id: value.into(),
            ..valid.clone()
        };
        assert_eq!(candidate.valid(), expected);
    }
}

#[test]
fn observations_pin_display_and_jpeg_limits() {
    use cma_runtime_wire::browser::{BrowserFrame, BrowserObservation, BrowserState};
    let idle = BrowserObservation::idle(BrowserState::Ready);
    for (address, ok) in [
        ("about:blank", true),
        ("https://example.invalid", true),
        ("https://example.invalid/", false),
        ("https://example.invalid?q=a", false),
        ("file:///tmp", false),
    ] {
        assert_eq!(
            BrowserObservation {
                address: Some(address.into()),
                ..idle.clone()
            }
            .valid(),
            ok
        );
    }
    let mut live = BrowserObservation {
        state: BrowserState::Live,
        context_id: Some("00000000-0000-4000-8000-000000000001".into()),
        frame: Some(BrowserFrame {
            sequence: 1,
            captured_at: "2026-01-01T00:00:00Z".into(),
            media_type: "image/jpeg".into(),
            width: 1280,
            height: 720,
            data: "/9j/".into(),
        }),
        ..idle
    };
    assert!(live.valid());
    live.frame.as_mut().unwrap().data = "/9j+".into();
    assert!(!live.valid());
    live.frame.as_mut().unwrap().data = "/9j/".into();
    live.observers = 16;
    assert!(live.valid());
    live.observers = 17;
    assert!(!live.valid());
    live.observers = 16;
    live.context_id = None;
    assert!(!live.valid());
}

#[test]
fn audit_retains_strict_order_and_lease_bounds() {
    use cma_runtime_wire::browser_control::{
        BrowserControlAudit, BrowserControlState, BrowserControlStatus,
    };
    let mut status = BrowserControlStatus {
        state: BrowserControlState::User,
        revision: 128,
        client_id: Some("é".repeat(32)),
        lease_token: None,
        expires_at: Some("x".repeat(32)),
        lease_duration_ms: 15000,
        operation_id: None,
        operation_revision: None,
        audit: (1..=128)
            .map(|revision| BrowserControlAudit {
                revision,
                kind: "input".into(),
                actor: String::new(),
                client_id: String::new(),
                operation_id: None,
                at: String::new(),
            })
            .collect(),
        audit_truncated_before: None,
    };
    assert!(status.valid());
    status.audit[127].revision = 127;
    assert!(!status.valid());
    status.audit[127].revision = 129;
    assert!(!status.valid());
    status.audit[127].revision = 128;
    status.audit[127].kind = "Input".into();
    assert!(!status.valid());
    status.audit[127].kind = "input".into();
    status.audit[127].operation_id = Some("not-a-uuid".into());
    assert!(!status.valid());
    status.audit[127].operation_id = None;
    status.client_id = Some("é".repeat(33));
    assert!(!status.valid());
    status.client_id = None;
    assert!(!status.valid());
}

#[test]
fn browser_idle_keeps_literal_defaults() {
    use cma_runtime_wire::browser::{BrowserObservation, BrowserState};

    let idle = BrowserObservation::idle(BrowserState::Paused);
    assert_eq!(
        serde_json::to_string(&idle).unwrap(),
        r#"{"state":"paused","context_id":null,"location":"Blank page","frame":null,"observers":0,"captures":0,"bytes":0,"min_interval_ms":1000,"fresh_for_ms":3000,"max_frame_bytes":262144,"max_observers":16}"#
    );
}

#[test]
fn browser_diagnostics_do_not_expose_payloads() {
    use cma_runtime_wire::browser::BrowserFrame;
    use cma_runtime_wire::browser_control::BrowserControlStatus;

    let frame: BrowserFrame = serde_json::from_str(
        r#"{"sequence":2,"captured_at":"fixture","media_type":"image/jpeg","width":1280,"height":720,"data":"dGVzdA=="}"#,
    )
    .unwrap();
    assert_eq!(
        format!("{frame:?}"),
        "BrowserFrame { sequence: 2, encoded_bytes: 8, .. }"
    );
    let input = BrowserInput::Text {
        text: "fixture input".into(),
    };
    assert_eq!(format!("{input:?}"), "BrowserInput([redacted])");
    let mut request = request();
    request.input = Some(input);
    request.lease_token = Some("fixture lease".into());
    assert_eq!(
        format!("{request:?}"),
        r#"BrowserControlRequest { agent_id: AgentSlot("a"), command: Status, operation_id: None, .. }"#
    );
    let status: BrowserControlStatus = serde_json::from_str(
        r#"{"state":"user","revision":8,"client_id":"fixture client","lease_token":"fixture lease","expires_at":null,"lease_duration_ms":15000,"operation_id":null,"operation_revision":null,"audit":[],"audit_truncated_before":null}"#,
    )
    .unwrap();
    assert_eq!(
        format!("{status:?}"),
        "BrowserControlStatus { state: User, revision: 8, .. }"
    );
}

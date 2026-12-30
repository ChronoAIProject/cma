use cma_runtime_wire::browser_control::{
    BrowserControlCommand, BrowserControlRequest, BrowserInput,
};
use cma_runtime_wire::AgentSlot;

#[test]
fn browser_input_agrees_at_both_public_boundaries() {
    let mut request = BrowserControlRequest {
        sandbox_id: "fixture-sandbox".into(),
        runtime_generation: 3,
        boot_id: "fixture-boot".into(),
        agent_id: AgentSlot::new("fixture-agent"),
        context_id: Some("00000000-0000-4000-8000-000000000001".into()),
        actor: "Fixture-Actor".into(),
        client_id: "Fixture-Client".into(),
        command: BrowserControlCommand::Input,
        operation_id: Some("00000000-0000-4000-8000-000000000002".into()),
        expected_revision: Some(7),
        lease_token: Some("00000000-0000-4000-8000-000000000003".into()),
        input: None,
    };
    assert!(!request.valid());

    let mut check = |input: BrowserInput, accepted: bool, case: &str| {
        assert_eq!(input.valid(), accepted, "input {case}");
        request.input = Some(input);
        assert_eq!(request.valid(), accepted, "request {case}");
    };

    for (x, y, accepted) in [
        (0, 0, true),
        (1279, 719, true),
        (1280, 719, false),
        (1279, 720, false),
        (u16::MAX, 0, false),
        (0, u16::MAX, false),
    ] {
        check(BrowserInput::Click { x, y }, accepted, &format!("{x},{y}"));
    }

    for (key, accepted) in [
        ("Backspace", true),
        ("Tab", true),
        ("Enter", true),
        ("Escape", true),
        ("Home", true),
        ("End", true),
        ("ArrowLeft", true),
        ("ArrowUp", true),
        ("ArrowRight", true),
        ("ArrowDown", true),
        ("Delete", true),
        ("", false),
        ("delete", false),
        ("Insert", false),
        (" Enter", false),
        ("Escape\0", false),
        ("Arrow", false),
        ("Énter", false),
    ] {
        check(BrowserInput::Key { key: key.into() }, accepted, key);
    }

    for (text, bytes, units, accepted) in [
        (String::new(), 0, 0, false),
        ("\0".into(), 1, 1, true),
        ("a".repeat(1024), 1024, 1024, true),
        ("a".repeat(1025), 1025, 1025, false),
        ("\u{ffff}".repeat(1024), 3072, 1024, true),
        ("\u{ffff}".repeat(1025), 3075, 1025, false),
        ("\u{10000}".repeat(512), 2048, 1024, true),
        ("\u{10000}".repeat(513), 2052, 1026, false),
        ("\u{10ffff}".repeat(513), 2052, 1026, false),
        (format!("{}🦀", "a".repeat(1022)), 1026, 1024, true),
        (format!("{}🦀", "a".repeat(1023)), 1027, 1025, false),
        ("🦀".repeat(1024), 4096, 2048, false),
        (format!("{}a", "🦀".repeat(1024)), 4097, 2049, false),
    ] {
        assert_eq!(text.len(), bytes);
        assert_eq!(text.encode_utf16().count(), units);
        check(
            BrowserInput::Text { text },
            accepted,
            &format!("{bytes} bytes, {units} units"),
        );
    }
}

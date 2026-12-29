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

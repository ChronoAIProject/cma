use crate::{cloned, copied, fields, rejects, wire, wrong_labels};
use cma_conversation_types::sandbox::agent_io::AgentInputOrder::{self, *};
use serde_json::json;

#[test]
fn order_tags_defaults_and_turn_numbers() {
    assert_eq!(AgentInputOrder::default(), Append);
    let append = r#"{"type":"append"}"#;
    wire(Append, append, "Append");
    wrong_labels::<AgentInputOrder>(append, "type", "append", &["Append", "queue"]);
    // Serde's internally tagged unit variant ignores surplus fields.
    for input in [
        r#"{"extra":true,"type":"append"}"#,
        r#"{"type":"append","turn_sequence":null}"#,
        r#"{"type":"append","turn_sequence":42,"extra":{}}"#,
    ] {
        let order = serde_json::from_str::<AgentInputOrder>(input).unwrap();
        assert_eq!(order, Append);
        assert_eq!(serde_json::to_string(&order).unwrap(), append);
    }

    let after = r#"{"type":"after_turn","turn_sequence":17}"#;
    wire(
        AfterTurn {
            turn_sequence: Some(17),
        },
        after,
        "AfterTurn { turn_sequence: Some(17) }",
    );
    fields::<AgentInputOrder>(
        after,
        "",
        &[("turn_sequence", json!(18))],
        &["turn_sequence"],
    );
    wrong_labels::<AgentInputOrder>(
        after,
        "type",
        "after_turn",
        &[
            "AfterTurn",
            "after_latest_turn",
            "AfterLatestTurn",
            "latest_turn",
        ],
    );
    let none = AfterTurn {
        turn_sequence: None,
    };
    wire(
        none,
        r#"{"type":"after_turn","turn_sequence":null}"#,
        "AfterTurn { turn_sequence: None }",
    );
    let omitted = serde_json::from_str::<AgentInputOrder>(r#"{"type":"after_turn"}"#).unwrap();
    assert_eq!(omitted, none);
    assert_eq!(
        serde_json::to_string(&omitted).unwrap(),
        r#"{"type":"after_turn","turn_sequence":null}"#
    );
    assert_ne!(
        none,
        AfterTurn {
            turn_sequence: Some(0)
        }
    );

    let interrupt = r#"{"type":"interrupt_after_turn","turn_sequence":17}"#;
    wire(
        InterruptAfterTurn { turn_sequence: 17 },
        interrupt,
        "InterruptAfterTurn { turn_sequence: 17 }",
    );
    fields::<AgentInputOrder>(interrupt, "", &[("turn_sequence", json!(18))], &[]);
    wrong_labels::<AgentInputOrder>(
        interrupt,
        "type",
        "interrupt_after_turn",
        &["InterruptAfterTurn", "interrupt"],
    );

    for tag in ["after_turn", "interrupt_after_turn"] {
        for bad in ["-1", "1.5", "18446744073709551616", r#""17""#, "true"] {
            rejects::<AgentInputOrder>(&format!(r#"{{"type":"{tag}","turn_sequence":{bad}}}"#));
        }
        rejects::<AgentInputOrder>(&format!(r#"{{"type":"{tag}","sequence":17}}"#));
    }
    rejects::<AgentInputOrder>(r#"{"kind":"append"}"#);
    rejects::<AgentInputOrder>(r#""append""#);
}

#[test]
fn latest_turn_is_written_as_after_turn_and_reads_as_after_turn() {
    let latest = AfterLatestTurn { turn_sequence: 17 };
    let copy = cloned(&latest);
    assert_eq!(copy, latest);
    assert_eq!(format!("{copy:?}"), "AfterLatestTurn { turn_sequence: 17 }");
    assert_ne!(copy, AfterLatestTurn { turn_sequence: 18 });
    let encoded = serde_json::to_string(&copy).unwrap();
    assert_eq!(encoded, r#"{"type":"after_turn","turn_sequence":17}"#);
    assert_eq!(
        serde_json::from_str::<AgentInputOrder>(&encoded).unwrap(),
        AfterTurn {
            turn_sequence: Some(17)
        }
    );
    rejects::<AgentInputOrder>(r#"{"type":"after_latest_turn","turn_sequence":17}"#);
    rejects::<AgentInputOrder>(r#"{"type":"after_latest_turn"}"#);
}

#[test]
fn dispatch_preserves_each_fence_except_latest() {
    let none = AfterTurn {
        turn_sequence: None,
    };
    let after = AfterTurn {
        turn_sequence: Some(17),
    };
    let latest = AfterLatestTurn { turn_sequence: 17 };
    let interrupt = InterruptAfterTurn { turn_sequence: 17 };
    let cases = [
        (Append, Append),
        (none, none),
        (after, after),
        (latest, after),
        (interrupt, interrupt),
    ];
    for (index, (input, expected)) in cases.iter().enumerate() {
        assert_eq!(copied(input).dispatch_order(), *expected);
        for (other_index, (other, _)) in cases.iter().enumerate() {
            assert_eq!(input == other, index == other_index);
        }
    }
    for number in [0, 1, 1 << 32, u64::MAX] {
        let after = AfterTurn {
            turn_sequence: Some(number),
        };
        let latest = AfterLatestTurn {
            turn_sequence: number,
        };
        let interrupt = InterruptAfterTurn {
            turn_sequence: number,
        };
        let json = format!(r#"{{"type":"after_turn","turn_sequence":{number}}}"#);
        assert_eq!(serde_json::to_string(&latest).unwrap(), json);
        assert_eq!(
            serde_json::from_str::<AgentInputOrder>(&json).unwrap(),
            after
        );
        assert_eq!(latest.dispatch_order(), after);
        assert_eq!(after.dispatch_order(), after);
        assert_eq!(interrupt.dispatch_order(), interrupt);
        let json = format!(r#"{{"type":"interrupt_after_turn","turn_sequence":{number}}}"#);
        assert_eq!(serde_json::to_string(&interrupt).unwrap(), json);
        assert_eq!(
            serde_json::from_str::<AgentInputOrder>(&json).unwrap(),
            interrupt
        );
    }
}

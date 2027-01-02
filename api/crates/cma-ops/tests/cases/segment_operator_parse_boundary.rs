use cma_ops::segment_operator_authority_rules::SegmentAccess;
use cma_ops::segment_operator_parse::{operation, SegmentAuditCommand, SegmentGateStatus};
use cma_ops::segment_operator_parse_rules::*;

#[test]
fn operator_cli_only_uses_the_first_argument() {
    for first in [
        "--agent-log-",
        "--agent-log-unrecognized",
        "--agent-log-audit-unknown",
        "--print-agent-log-operator-role",
    ] {
        assert!(segment_operator_cli_selected(Some(first)), "{first}");
    }
    for first in [
        "",
        "--agent-log",
        "--print-agent-log-operator-role=gate-write",
        "--help",
    ] {
        assert!(!segment_operator_cli_selected(Some(first)), "{first}");
    }
    assert!(!segment_operator_cli_selected(None));
}

#[test]
fn operator_shape_preserves_owner_parser_and_original_inputs() {
    let strings = args;
    for flag in [
        "--agent-log-gate-status",
        "--agent-log-gate-close",
        "--agent-log-gate-replace",
    ] {
        assert!(matches!(
            segment_operator_shape(&args(&[flag])),
            Ok(SegmentOperationInput::Gate)
        ));
    }
    assert!(matches!(
        segment_operator_shape(&args(&[
            "--agent-log-audit-nonexistent",
            "fixture",
            "audit"
        ])),
        Ok(SegmentOperationInput::Audit)
    ));
    assert!(matches!(
        segment_operator_shape(&args(&["--agent-log-active-proof-prepare", "agent-é"])),
        Ok(SegmentOperationInput::ActiveProof("agent-é"))
    ));
    assert!(matches!(
        segment_operator_shape(&args(&[
            "--agent-log-legacy-answer-prepare",
            "agent-é",
            "+002"
        ])),
        Ok(SegmentOperationInput::LegacyAnswer {
            agent: "agent-é",
            sequence: "+002"
        })
    ));
    for (role, access) in [
        ("audit", SegmentAccess::Audit),
        ("active-proof", SegmentAccess::ActiveProof),
        ("legacy-answer", SegmentAccess::LegacyAnswer),
        ("gate-read", SegmentAccess::GateRead),
        ("gate-write", SegmentAccess::GateWrite),
    ] {
        assert!(matches!(
            segment_operator_shape(&args(&["--print-agent-log-operator-role", role])),
            Ok(SegmentOperationInput::Role(observed)) if observed == access
        ));
    }
    assert!(matches!(
        segment_operator_shape(&args(&["--print-agent-log-operator-role", "Gate-Write"])),
        Err("unknown operator role")
    ));
    for args in [
        &[][..],
        &["--print-agent-log-operator-role", "audit", "extra"],
        &["--agent-log-legacy-answer-prepare", "*", "8"],
        &["--agent-log-active-proof-prepare", "-agent"],
        &["--agent-log-gate-unknown", "test"],
    ] {
        assert!(matches!(
            segment_operator_shape(&strings(args)),
            Err("unsupported Agent log operator arguments")
        ));
    }

    assert_eq!(segment_operator_gate_access(true), SegmentAccess::GateRead);
    assert_eq!(
        segment_operator_gate_access(false),
        SegmentAccess::GateWrite
    );
}

#[test]
fn operator_keeps_original_text_and_legacy_sequence_bounds() {
    assert_eq!(segment_operator_database(&"x".repeat(63)), Ok(()));
    assert_eq!(
        segment_operator_database(&"x".repeat(64)),
        Err("invalid database name")
    );
    assert_eq!(segment_operator_database(&"é".repeat(31)), Ok(()));
    assert_eq!(
        segment_operator_database(&"é".repeat(32)),
        Err("invalid database name")
    );
    for invalid in [
        "",
        "a/b",
        "a\\b",
        "a.b",
        "a\"b",
        "a$b",
        "a\0b",
        "a\u{2003}b",
    ] {
        assert_eq!(
            segment_operator_database(invalid),
            Err("invalid database name")
        );
    }
    assert!(segment_operator_agent(&"é".repeat(256)));
    assert!(!segment_operator_agent(&"é".repeat(257)));
    for invalid in ["", "*", "-agent", "a\u{2003}b", "a\u{001f}b", "a\u{0080}b"] {
        assert!(!segment_operator_agent(invalid));
    }
    for (wire, expected) in [
        ("+002", Ok(2)),
        ("1", Err("invalid legacy answer sequence")),
        ("-2", Err("invalid legacy answer sequence")),
        (" 2", Err("invalid legacy answer sequence")),
        ("9223372036854775807", Ok(9223372036854775807)),
        ("9223372036854775808", Err("invalid legacy answer sequence")),
    ] {
        assert_eq!(
            segment_operator_legacy_sequence(wire.parse::<i64>().ok()),
            expected
        );
    }
}

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).into()).collect()
}

struct Gate(bool);

impl SegmentGateStatus for Gate {
    fn is_status(&self) -> bool {
        self.0
    }
}

#[test]
fn operator_dispatch_invokes_only_the_selected_owner_parser() {
    let gate_arguments = args(&["--agent-log-gate-close", "fixture-gate", "7"]);
    let selected = operation::<Gate, &str>(
        &gate_arguments,
        |actual| {
            assert_eq!(actual, gate_arguments);
            Ok(Gate(false))
        },
        |_| panic!("unexpected audit parser"),
    )
    .unwrap();
    assert!(matches!(selected, SegmentOperation::Gate(Gate(false))));
    assert_eq!(selected.access(), SegmentAccess::GateWrite);

    let audit_arguments = args(&["--agent-log-audit-unit", "agent-original", "audit-original"]);
    let selected = operation::<Gate, &str>(
        &audit_arguments,
        |_| panic!("unexpected gate parser"),
        |actual| {
            assert_eq!(actual, audit_arguments);
            Ok(SegmentAuditCommand {
                action: "run",
                agent: "agent-original".into(),
                id: "audit-original".into(),
            })
        },
    )
    .unwrap();
    assert_eq!(selected.access(), SegmentAccess::Audit);
    assert!(
        matches!(selected, SegmentOperation::Audit { action: "run", agent, id }
        if agent == "agent-original" && id == "audit-original")
    );

    let selected = operation::<Gate, &str>(
        &args(&[
            "--agent-log-legacy-answer-prepare",
            "agent-original",
            "+002",
        ]),
        |_| panic!("unexpected gate parser"),
        |_| panic!("unexpected audit parser"),
    )
    .unwrap();
    assert_eq!(selected.access(), SegmentAccess::LegacyAnswer);
    assert!(
        matches!(selected, SegmentOperation::LegacyAnswer { agent, sequence: 2 }
        if agent == "agent-original")
    );
}

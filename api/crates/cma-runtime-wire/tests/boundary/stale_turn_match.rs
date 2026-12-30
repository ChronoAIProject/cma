use cma_runtime_wire::{
    prompt_identity::PromptIdentity,
    runtime::RuntimeHandle,
    stale_turn::{SealedOutput, StaleTurnSeal, StaleTurnTarget},
    AgentSlot, RuntimeOutputSource,
};

const STREAM: &str = "3c19b180-a41d-4367-9be7-f09d7fb4c8cb";
const OTHER_STREAM: &str = "3c19b180-a41d-4367-9be7-f09d7fb4c8cc";

fn target() -> StaleTurnTarget {
    StaleTurnTarget {
        sandbox_id: "sandbox".into(),
        slot: AgentSlot::new("agent"),
        runtime: RuntimeHandle::new("opaque:address"),
        runtime_boot: "0123456789ABCDEF0123456789abcdef".into(),
        runtime_generation: 11,
        conversation_id: "conversation".into(),
        conversation_generation: 12,
        command_id: "command".into(),
        operation_sequence: 13,
        turn_sequence: 14,
        writer_epoch: 15,
        stream_id: Some(STREAM.into()),
    }
}

fn seal(target: &StaleTurnTarget, version: u32) -> StaleTurnSeal {
    StaleTurnSeal {
        version,
        target: target.clone(),
        prompt_id: PromptIdentity::new("conversation", 12, 14).as_str().into(),
        stop_receipt_id: "stop-key".into(),
        output: SealedOutput::Through {
            source: RuntimeOutputSource {
                stream_id: STREAM.into(),
                cursor: 1,
                native_conversation_id: "conversation".into(),
                payload_sha256: "A".repeat(64),
            },
        },
    }
}

#[test]
fn stale_target_keeps_exact_field_bounds() {
    let good = target();
    assert!(good.is_valid());
    assert!(StaleTurnTarget {
        sandbox_id: "é".repeat(128),
        ..good.clone()
    }
    .is_valid());
    assert!(StaleTurnTarget {
        runtime: RuntimeHandle::new("x".repeat(512)),
        ..good.clone()
    }
    .is_valid());
    assert!(StaleTurnTarget {
        conversation_id: "x".repeat(1024),
        ..good.clone()
    }
    .is_valid());
    assert!(StaleTurnTarget {
        stream_id: None,
        ..good.clone()
    }
    .is_valid());
    for bad in [
        StaleTurnTarget {
            sandbox_id: "é".repeat(129),
            ..good.clone()
        },
        StaleTurnTarget {
            slot: AgentSlot::new("bad\0slot"),
            ..good.clone()
        },
        StaleTurnTarget {
            runtime: RuntimeHandle::new("x".repeat(513)),
            ..good.clone()
        },
        StaleTurnTarget {
            runtime_boot: "G".repeat(32),
            ..good.clone()
        },
        StaleTurnTarget {
            runtime_generation: 0,
            ..good.clone()
        },
        StaleTurnTarget {
            conversation_id: "x".repeat(1025),
            ..good.clone()
        },
        StaleTurnTarget {
            conversation_generation: 0,
            ..good.clone()
        },
        StaleTurnTarget {
            command_id: "".into(),
            ..good.clone()
        },
        StaleTurnTarget {
            operation_sequence: 0,
            ..good.clone()
        },
        StaleTurnTarget {
            turn_sequence: 0,
            ..good.clone()
        },
        StaleTurnTarget {
            writer_epoch: 0,
            ..good.clone()
        },
        StaleTurnTarget {
            stream_id: Some("not-a-uuid".into()),
            ..good.clone()
        },
    ] {
        assert!(!bad.is_valid(), "{bad:?}");
    }
}

#[test]
fn stale_seal_matches_only_its_version_key_and_target() {
    let expected = target();
    let sealed = seal(&expected, 1);
    let unwritten = seal(&expected, 2);
    assert!(sealed.matches(&expected));
    assert!(sealed.matches_admitted_stop(&expected, "stop-key"));
    assert!(!sealed.matches_admitted_stop(&expected, "other"));
    assert!(!sealed.matches_unwritten(&expected));
    assert!(!unwritten.matches(&expected));
    assert!(!unwritten.matches_admitted_stop(&expected, "stop-key"));
    assert!(unwritten.matches_unwritten(&expected));
    assert!(!seal(&expected, 3).matches(&expected));

    let unidentified = StaleTurnTarget {
        stream_id: None,
        ..expected.clone()
    };
    assert!(seal(&unidentified, 1).matches(&unidentified));
    assert!(!seal(&unidentified, 2).matches_unwritten(&unidentified));

    for different in [
        StaleTurnTarget {
            sandbox_id: "other".into(),
            ..expected.clone()
        },
        StaleTurnTarget {
            slot: AgentSlot::new("other"),
            ..expected.clone()
        },
        StaleTurnTarget {
            runtime: RuntimeHandle::new("another:address"),
            ..expected.clone()
        },
        StaleTurnTarget {
            runtime_boot: "a".repeat(32),
            ..expected.clone()
        },
        StaleTurnTarget {
            runtime_generation: 17,
            ..expected.clone()
        },
        StaleTurnTarget {
            conversation_id: "other".into(),
            ..expected.clone()
        },
        StaleTurnTarget {
            conversation_generation: 18,
            ..expected.clone()
        },
        StaleTurnTarget {
            command_id: "other".into(),
            ..expected.clone()
        },
        StaleTurnTarget {
            operation_sequence: 19,
            ..expected.clone()
        },
        StaleTurnTarget {
            turn_sequence: 20,
            ..expected.clone()
        },
        StaleTurnTarget {
            writer_epoch: 21,
            ..expected.clone()
        },
        StaleTurnTarget {
            stream_id: Some(OTHER_STREAM.into()),
            ..expected.clone()
        },
    ] {
        assert!(!sealed.matches(&different), "{different:?}");
        assert!(!unwritten.matches_unwritten(&different));
    }
    let invalid = StaleTurnTarget {
        writer_epoch: 0,
        ..expected
    };
    assert!(!seal(&invalid, 1).matches(&invalid));
    assert!(!seal(&invalid, 2).matches_unwritten(&invalid));
}

#[test]
fn stale_seal_requires_prompt_receipt_and_exact_output_position() {
    let expected = target();
    let mut proof = seal(&expected, 1);
    assert!(proof.matches(&expected));
    proof.prompt_id = PromptIdentity::new("conversation", 11, 14).as_str().into();
    assert!(!proof.matches(&expected));
    proof = seal(&expected, 1);
    proof.stop_receipt_id = "bad\0receipt".into();
    assert!(!proof.matches(&expected));
    proof = seal(&expected, 1);
    let SealedOutput::Through { source } = proof.output.clone() else {
        unreachable!()
    };
    for invalid in [
        RuntimeOutputSource {
            stream_id: OTHER_STREAM.into(),
            ..source.clone()
        },
        RuntimeOutputSource {
            stream_id: "malformed".into(),
            ..source.clone()
        },
        RuntimeOutputSource {
            native_conversation_id: "other".into(),
            ..source.clone()
        },
        RuntimeOutputSource {
            cursor: 0,
            ..source.clone()
        },
        RuntimeOutputSource {
            cursor: u64::MAX,
            ..source.clone()
        },
        RuntimeOutputSource {
            payload_sha256: "g".repeat(64),
            ..source.clone()
        },
    ] {
        proof.output = SealedOutput::Through { source: invalid };
        assert!(!proof.matches(&expected));
    }
    proof.output = SealedOutput::Through {
        source: RuntimeOutputSource {
            cursor: u64::MAX - 1,
            ..source
        },
    };
    assert!(proof.matches(&expected));
    proof.output = SealedOutput::Empty {
        stream_id: STREAM.into(),
    };
    assert!(proof.matches(&expected));
    proof.output = SealedOutput::Empty {
        stream_id: OTHER_STREAM.into(),
    };
    assert!(!proof.matches(&expected));
}

use cma_runtime_wire::{
    prompt_identity::PromptIdentity,
    runtime::RuntimeHandle,
    stale_turn::{SealedOutput, StaleTurnSeal, StaleTurnTarget, SEAL_VERSION},
    AgentSlot, RuntimeOutputSource,
};

const STREAM: &str = "3c19b180-a41d-4367-9be7-f09d7fb4c8cb";

fn target() -> StaleTurnTarget {
    StaleTurnTarget {
        sandbox_id: "sandbox".into(),
        slot: AgentSlot::new("slot"),
        runtime: RuntimeHandle::new("opaque:address"),
        runtime_boot: "01abEF8901abEF8901abEF8901abEF89".into(),
        runtime_generation: 1,
        conversation_id: "conversation".into(),
        conversation_generation: 2,
        command_id: "command".into(),
        operation_sequence: 3,
        turn_sequence: 4,
        writer_epoch: 5,
        stream_id: Some(STREAM.into()),
    }
}

#[test]
fn stale_turn_stream_and_boot_keep_exact_wire_grammar() {
    assert!(target().is_valid());
    for stream in [
        "3c19b180a41d43679be7f09d7fb4c8cb",
        "{3c19b180-a41d-4367-9be7-f09d7fb4c8cb}",
        "gc19b180-a41d-4367-9be7-f09d7fb4c8cb",
    ] {
        let mut target = target();
        target.stream_id = Some(stream.into());
        assert!(!target.is_valid(), "{stream}");
    }
    for boot in [
        "01abEF8901abEF8901abEF8901abEF8",
        "01abEF8901abEF8901abEF8901abEF890",
        "01abEF8901abEF8901abEF8901abEG89",
    ] {
        let mut target = target();
        target.runtime_boot = boot.into();
        assert!(!target.is_valid(), "{boot}");
    }
}

#[test]
fn durable_output_requires_exact_presence_and_fields() {
    let target = target();
    let prompt = target.prompt();
    assert_eq!(prompt, PromptIdentity::new("conversation", 2, 4));
    let mut seal = StaleTurnSeal {
        version: SEAL_VERSION,
        prompt_id: prompt.as_str().into(),
        stop_receipt_id: "stop".into(),
        target,
        output: SealedOutput::Empty {
            stream_id: STREAM.into(),
        },
    };
    let source = RuntimeOutputSource {
        stream_id: STREAM.into(),
        cursor: 7,
        native_conversation_id: "conversation".into(),
        payload_sha256: "a".repeat(64),
    };

    assert!(seal.matches_durable_output(None));
    assert!(!seal.matches_durable_output(Some(&source)));
    seal.output = SealedOutput::Through {
        source: source.clone(),
    };
    assert!(!seal.matches_durable_output(None));
    assert!(seal.matches_durable_output(Some(&source)));
    for other in [
        RuntimeOutputSource {
            stream_id: "other".into(),
            ..source.clone()
        },
        RuntimeOutputSource {
            cursor: 8,
            ..source.clone()
        },
        RuntimeOutputSource {
            native_conversation_id: "other".into(),
            ..source.clone()
        },
        RuntimeOutputSource {
            payload_sha256: "b".repeat(64),
            ..source.clone()
        },
    ] {
        assert!(!seal.matches_durable_output(Some(&other)));
    }
}

#[test]
fn sealed_output_keeps_exact_serde_shape() {
    for bytes in [
        r#"{"position":"empty","stream_id":"stream"}"#,
        r#"{"position":"through","source":{"stream_id":"stream","cursor":7,"native_conversation_id":"conversation","payload_sha256":"digest"}}"#,
    ] {
        let output: SealedOutput = serde_json::from_str(bytes).unwrap();
        assert_eq!(serde_json::to_string(&output).unwrap(), bytes);
    }
    for refused in [
        r#"{"position":"unknown","stream_id":"stream"}"#,
        r#"{"position":"empty","stream_id":"stream","extra":0}"#,
        r#"{"position":"through","source":{"stream_id":"stream","cursor":7,"native_conversation_id":"conversation","payload_sha256":"digest","extra":0}}"#,
        r#"{"position":"through","source":{"stream_id":"stream","native_conversation_id":"conversation","payload_sha256":"digest"}}"#,
    ] {
        assert!(
            serde_json::from_str::<SealedOutput>(refused).is_err(),
            "{refused}"
        );
    }
}

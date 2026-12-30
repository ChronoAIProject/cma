use cma_conversation_types::sandbox::agent_io::{external_event_key, ExternalEventContext};
use cma_conversation_types::ConversationValueError;
use serde_json::{json, Value};

fn context() -> ExternalEventContext {
    ExternalEventContext {
        provider_conversation_id: Some("Provider".into()),
        source_id: "Source".into(),
        conversation_id: "Conversation".into(),
        event_id: "Event".into(),
        reference: " Ref/雪 ".into(),
        payload: json!({"items":[1, null, false]}),
    }
}

fn invalid(event: &ExternalEventContext) {
    let error = event.validate().unwrap_err();
    assert_eq!(
        error,
        ConversationValueError::InvalidRequest("external event context is invalid".into())
    );
    assert_eq!(
        error.to_string(),
        "agent request is invalid: external event context is invalid"
    );
}

#[test]
fn each_identifier_and_reference_has_its_own_byte_limit() {
    let mut event = context();
    event.provider_conversation_id = None;
    assert_eq!(event.validate(), Ok(()));
    type Field = fn(&mut ExternalEventContext) -> &mut String;
    let limits: [(&str, Field, usize); 5] = [
        ("source", |e| &mut e.source_id, 512),
        (
            "provider",
            |e| e.provider_conversation_id.as_mut().unwrap(),
            512,
        ),
        ("conversation", |e| &mut e.conversation_id, 512),
        ("event", |e| &mut e.event_id, 512),
        ("reference", |e| &mut e.reference, 4096),
    ];
    for (label, field, limit) in limits {
        for value in [
            "x".into(),
            "雪".into(),
            " x y ".into(),
            "\u{00a0}雪\u{3000}".into(),
            "\u{200b}".into(),
            "a".repeat(limit - 1),
            "a".repeat(limit),
            "🦊".repeat(limit / 4),
            format!("{}é", "x".repeat(limit - 2)),
        ] {
            let mut event = context();
            *field(&mut event) = value;
            assert_eq!(event.validate(), Ok(()), "{label}");
        }
        for value in [
            String::new(),
            " ".into(),
            "  ".into(),
            "\u{00a0}\u{2003}\u{3000}".into(),
            "x".repeat(limit + 1),
            format!("{}é", "x".repeat(limit - 1)),
            format!("{} ", "x".repeat(limit)),
            format!("{}🦊", "x".repeat(limit - 3)),
            "\0a".into(),
            "\tleft".into(),
            "a\tb".into(),
            "a\nb".into(),
            "a\r".into(),
            "a\u{007f}b".into(),
            "a\u{0080}b".into(),
            "a\u{009f}b".into(),
        ] {
            let mut event = context();
            *field(&mut event) = value;
            invalid(&event);
        }
        for control in ('\0'..='\u{1f}').chain('\u{7f}'..='\u{9f}') {
            let mut event = context();
            *field(&mut event) = format!("left{control}right");
            invalid(&event);
        }
    }

    let mut event = context();
    for (_, field, limit) in limits {
        *field(&mut event) = "a".repeat(limit);
    }
    event.payload = json!({"x": "a".repeat(1_048_568)});
    assert_eq!(serde_json::to_vec(&event.payload).unwrap().len(), 1_048_576);
    assert_eq!(event.validate(), Ok(()));
    event.payload = json!({"x": "a".repeat(1_048_569)});
    assert_eq!(serde_json::to_vec(&event.payload).unwrap().len(), 1_048_577);
    invalid(&event);
}

#[test]
fn simultaneous_bad_fields_share_one_error_without_fallback() {
    let mut event = context();
    event.source_id.clear();
    event.provider_conversation_id = Some("".into());
    event.conversation_id.clear();
    event.event_id = " ".into();
    event.reference = "\t".into();
    event.payload = Value::Null;
    invalid(&event);
    event.source_id = "s".into();
    invalid(&event);
    event.provider_conversation_id = None;
    invalid(&event);
    event.conversation_id = "c".into();
    invalid(&event);
    event.event_id = "e".into();
    invalid(&event);
    event.reference = "r".into();
    invalid(&event);
    event.payload = json!({});
    assert_eq!(event.validate(), Ok(()));
    event.provider_conversation_id = Some("p".into());
    event.conversation_id = "".into();
    invalid(&event);
}

#[test]
fn only_the_payload_must_be_an_object() {
    let mut event = context();
    for payload in [
        json!({}),
        json!({"":null}),
        json!({"type":"x","reference":"a\nb","n":[1.25,{"nested":true}]}),
    ] {
        event.payload = payload;
        assert_eq!(event.validate(), Ok(()));
    }
    for payload in [
        Value::Null,
        json!(false),
        json!(0),
        json!(1.25),
        json!("{}"),
        json!([]),
        json!([{}]),
    ] {
        event.payload = payload;
        invalid(&event);
    }
}

#[test]
fn payload_limit_counts_compact_json_bytes_including_escapes() {
    let mut event = context();
    // The framing {"x":""} occupies eight bytes. A newline or escaped
    // quote adds two bytes, NUL adds six, and the fox occupies four.
    for (bytes, value, accepted) in [
        (1_048_575, "a".repeat(1_048_567), true),
        (1_048_576, "a".repeat(1_048_568), true),
        (1_048_577, "a".repeat(1_048_569), false),
        (1_048_576, "🦊".repeat(262_142), true),
        (1_048_577, format!("{}🦊", "a".repeat(1_048_565)), false),
        (1_048_576, format!("{}\n\"\\", "a".repeat(1_048_562)), true),
        (1_048_577, format!("{}\0", "a".repeat(1_048_563)), false),
    ] {
        event.payload = json!({"x": value});
        assert_eq!(serde_json::to_vec(&event.payload).unwrap().len(), bytes);
        if accepted {
            assert_eq!(event.validate(), Ok(()), "{bytes}");
        } else {
            invalid(&event);
        }
    }
    event.payload = json!({("a".repeat(1_048_571)): 0});
    invalid(&event);
}

#[test]
fn event_key_pins_tuple_order_framing_and_utf8_bytes() {
    let key: fn(&str, &str, &str) -> String = external_event_key;
    for (authority, conversation, event, expected) in [
        (
            "",
            "",
            "",
            "799c55d702efedb7750db18b36386fc3a3f4be7dddcfb649adeb41a3ed0da228",
        ),
        (
            "A",
            "C",
            "E",
            "732efa96b9364dd86d8578dbd06ceec194b90e8cad7f80bfd0038dff81752735",
        ),
        (
            "",
            "C",
            "E",
            "913f582ff42c93317de4200158f057d157ae30b8a5e35cabf36c03dc6960c60b",
        ),
        (
            "A",
            "",
            "E",
            "8d4ba1bae6e0986b72cf829b3912d6702861bab9740235716ca3b0478dced242",
        ),
        (
            "A",
            "C",
            "",
            "1fbdcf9d3331f1d49da4593abed6e4d67ece470d25609c380646c9ad4dfafbc9",
        ),
        (
            "B",
            "C",
            "E",
            "ebf8ea811716c07299714d4d27ae23e35a31f4ed931ff56bff9f224cb334aaed",
        ),
        (
            "A",
            "D",
            "E",
            "d2c1bcb7753bbe9c02f4edf352d49a58b8a7c6ae7e306896efc287949b63e664",
        ),
        (
            "A",
            "C",
            "F",
            "bdfb64d8b1be6e9b4ce15e367ccf73194eb95038c1b9a31b12a382c9908c05fd",
        ),
        (
            "a:b",
            "c",
            "d",
            "9d98e0ac22ddeab53928c6b882d16f85d9334764b88835b35046cbdeff58a31a",
        ),
        (
            "a",
            "b:c",
            "d",
            "23d70dccb9965554f7c70ec65b177de6965439f7894dddd329072b422c51b2d1",
        ),
        (
            "a",
            "b",
            "c:d",
            "05e4a3f0038d6752149aed65db36349e6570b0d9f40845c2ab0c439f5231b88f",
        ),
        (
            " Au:α ",
            " C\"\\\n ",
            "E\0/🦊",
            "491645de923806900c9c7eb50375b7d91b4110c8d429bdd94d99b7076fdbb268",
        ),
        (
            "é",
            "e\u{301}",
            "雪",
            "7024c17b80f2bb237c970791a6e69565d22944df2adeee54ff34c9dce5512ee7",
        ),
        (
            "e\u{301}",
            "é",
            "雪",
            "467f4b1ab2a7d3c6317d62d6d2096ebd2b85ceabd5370ebca781394777955baa",
        ),
        (
            "a",
            "c",
            "e",
            "a73da2902dedd07e26c74781f5790e57d6e8f3a80e3c0f1fa941a6b32e138e1f",
        ),
        (
            "A",
            "C",
            "E ",
            "3a91bf14c19d8cc1e59c39a5b0af1168eecbfd672e55a8e973d0f7c335384d1f",
        ),
        (
            "A",
            " C",
            "E",
            "b682baef19953c0f0c3fb104b92ff1b175d5c75c54ad433eff1405af3af2ed1b",
        ),
        (
            " A",
            "C",
            "E",
            "5a98d78f15075e00172a6e6303f13817776bea88a589c70266abe4565926b39b",
        ),
    ] {
        assert_eq!(key(authority, conversation, event), expected);
    }
}

#[test]
fn blank_unicode_scalar_is_rejected_in_each_event_text_field() {
    let valid = ExternalEventContext {
        provider_conversation_id: Some("provider".into()),
        source_id: "source".into(),
        conversation_id: "conversation".into(),
        event_id: "event".into(),
        reference: "reference".into(),
        payload: json!({}),
    };
    type Field = fn(&mut ExternalEventContext) -> &mut String;
    let fields: [(&str, Field); 5] = [
        ("provider", |event| {
            event.provider_conversation_id.as_mut().unwrap()
        }),
        ("source", |event| &mut event.source_id),
        ("conversation", |event| &mut event.conversation_id),
        ("event", |event| &mut event.event_id),
        ("reference", |event| &mut event.reference),
    ];
    for (name, field) in fields {
        // Control whitespace is covered separately. These scalars are allowed
        // alongside text and cannot make a field nonblank on their own.
        for blank in [
            ' ', '\u{00a0}', '\u{1680}', '\u{2000}', '\u{2001}', '\u{2002}', '\u{2003}',
            '\u{2004}', '\u{2005}', '\u{2006}', '\u{2007}', '\u{2008}', '\u{2009}', '\u{200a}',
            '\u{2028}', '\u{2029}', '\u{202f}', '\u{205f}', '\u{3000}',
        ] {
            let mut event = valid.clone();
            *field(&mut event) = blank.to_string();
            assert_eq!(
                event.validate(),
                Err(ConversationValueError::InvalidRequest(
                    "external event context is invalid".into()
                )),
                "{name} U+{:04X}",
                blank as u32
            );
            *field(&mut event) = format!("{blank}left{blank}right{blank}");
            assert_eq!(event.validate(), Ok(()), "{name} U+{:04X}", blank as u32);
        }
    }
}

#[test]
fn payload_budget_counts_the_framing_of_all_object_members() {
    let mut event = ExternalEventContext {
        provider_conversation_id: None,
        source_id: "source".into(),
        conversation_id: "conversation".into(),
        event_id: "event".into(),
        reference: "reference".into(),
        payload: json!({}),
    };
    // {"small":"B","span":""} is 23 bytes, including the comma.
    event.payload = json!({"small": "B", "span": "A".repeat(1_048_553)});
    assert_eq!(event.validate(), Ok(()));

    event.payload = json!({"small": "B", "span": "A".repeat(1_048_554)});
    assert_eq!(
        event.validate(),
        Err(ConversationValueError::InvalidRequest(
            "external event context is invalid".into()
        ))
    );
}

#[test]
fn runtime_reference_renders_the_verbatim_suffix() {
    let mut event = context();
    for (reference, expected) in [
        ("", "\n\nevent_ref: "),
        ("  Ref/雪  ", "\n\nevent_ref:   Ref/雪  "),
        ("first\nsecond", "\n\nevent_ref: first\nsecond"),
        ("a\"b\\c", "\n\nevent_ref: a\"b\\c"),
    ] {
        event.reference = reference.into();
        assert_eq!(event.runtime_reference(), expected);
    }

    // Rendering is independent of validation and all other event fields.
    event.provider_conversation_id = None;
    event.source_id.clear();
    event.conversation_id.clear();
    event.event_id.clear();
    event.payload = Value::Null;
    assert_eq!(event.runtime_reference(), "\n\nevent_ref: a\"b\\c");
}

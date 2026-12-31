use super::vocabulary::assert_serialized_struct_name;
use crate::{fields, rejects, wire, wrong_labels};
use cma_conversation_types::sandbox::{
    agent_io::{
        AgentAttachmentReference, AgentAuthorizationRevision, AgentCommandSource, AgentContent,
        AgentSourceKind, ExternalEventContext,
    },
    answer_deliverables::DeliverableResource,
};
use serde::{
    de::{self, Visitor},
    Deserialize,
};
use serde_json::{json, Value};

#[test]
fn command_source_keeps_kind_and_reference() {
    let json = r#"{"kind":"user_interface","reference":" Ref/雪 "}"#;
    let source = AgentCommandSource {
        kind: AgentSourceKind::UserInterface,
        reference: " Ref/雪 ".into(),
    };
    assert_serialized_struct_name(&source, "AgentCommandSource");
    assert_eq!(
        AgentCommandSource::deserialize(NamedStruct {
            name: "AgentCommandSource",
            json,
        })
        .unwrap(),
        source
    );
    wire(
        source,
        json,
        r#"AgentCommandSource { kind: UserInterface, reference: " Ref/雪 " }"#,
    );
    fields::<AgentCommandSource>(
        json,
        "",
        &[("kind", json!("api")), ("reference", json!("Ref/雪"))],
        &[],
    );
    for bad in [
        r#"{"type":"api","reference":"r"}"#,
        r#"{"kind":"api","ref":"r"}"#,
        r#"{"kind":"ui","reference":"r"}"#,
        r#"{"kind":"api","reference":42}"#,
    ] {
        rejects::<AgentCommandSource>(bad);
    }
    wire(
        AgentCommandSource {
            kind: AgentSourceKind::Channel,
            reference: "".into(),
        },
        r#"{"kind":"channel","reference":""}"#,
        r#"AgentCommandSource { kind: Channel, reference: "" }"#,
    );
}

struct NamedStruct<'de> {
    name: &'static str,
    json: &'de str,
}

impl<'de> de::Deserializer<'de> for NamedStruct<'de> {
    type Error = serde_json::Error;

    fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Self::Error> {
        Err(de::Error::custom("fixture expects a Serde struct"))
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        assert_eq!(name, self.name);
        serde_json::Deserializer::from_str(self.json).deserialize_struct(name, fields, visitor)
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf option unit unit_struct newtype_struct seq tuple tuple_struct
        map enum identifier ignored_any
    }
}

#[test]
fn authorization_fields_and_independent_optional_defaults() {
    let json = r#"{"authority_id":" Auth ","policy_revision":3,"grant_revision":8,"replay_principal":"p"}"#;
    let full = AgentAuthorizationRevision {
        authority_id: " Auth ".into(),
        policy_revision: 3,
        grant_revision: Some(8),
        replay_principal: Some("p".into()),
    };
    wire(
        full,
        json,
        r#"AgentAuthorizationRevision { authority_id: " Auth ", policy_revision: 3, grant_revision: Some(8), replay_principal: Some("p") }"#,
    );
    fields::<AgentAuthorizationRevision>(
        json,
        "",
        &[
            ("authority_id", json!("Auth")),
            ("policy_revision", json!(4)),
            ("grant_revision", json!(9)),
            ("replay_principal", json!("P")),
        ],
        &["grant_revision", "replay_principal"],
    );
    let without_grant = r#"{"authority_id":" Auth ","policy_revision":3,"grant_revision":null,"replay_principal":"p"}"#;
    let without_principal = r#"{"authority_id":" Auth ","policy_revision":3,"grant_revision":8}"#;
    let neither = r#"{"authority_id":" Auth ","policy_revision":3,"grant_revision":null}"#;
    for (input, output, grant, principal) in [
        (
            r#"{"authority_id":" Auth ","policy_revision":3,"replay_principal":"p"}"#,
            without_grant,
            None,
            Some("p"),
        ),
        (without_grant, without_grant, None, Some("p")),
        (without_principal, without_principal, Some(8), None),
        (
            r#"{"authority_id":" Auth ","policy_revision":3,"grant_revision":8,"replay_principal":null}"#,
            without_principal,
            Some(8),
            None,
        ),
        (
            r#"{"authority_id":" Auth ","policy_revision":3}"#,
            neither,
            None,
            None,
        ),
        (
            r#"{"authority_id":" Auth ","policy_revision":3,"replay_principal":null}"#,
            neither,
            None,
            None,
        ),
        (neither, neither, None, None),
        (
            r#"{"authority_id":" Auth ","policy_revision":3,"grant_revision":null,"replay_principal":null}"#,
            neither,
            None,
            None,
        ),
    ] {
        let actual = serde_json::from_str::<AgentAuthorizationRevision>(input).unwrap();
        assert_eq!(
            actual,
            AgentAuthorizationRevision {
                authority_id: " Auth ".into(),
                policy_revision: 3,
                grant_revision: grant,
                replay_principal: principal.map(String::from),
            }
        );
        assert_eq!(serde_json::to_string(&actual).unwrap(), output);
    }
    for invalid in [
        r#"{"authority_id":"A","policy_revision":-1}"#,
        r#"{"authority_id":"A","policy_revision":1,"grant_revision":1.5}"#,
        r#"{"authority_id":"A","policy_revision":1,"replay_principal":false}"#,
        r#"{"authority_id":"A","policy_revision":1,"principal":"p"}"#,
        r#"{"authority_id":"A","policy_revision":1,"grant":8}"#,
        r#"{"authority":"A","policy_revision":1}"#,
        r#"{"authority_id":"A","revision":1}"#,
    ] {
        rejects::<AgentAuthorizationRevision>(invalid);
    }
    wire(
        AgentAuthorizationRevision {
            authority_id: "".into(),
            policy_revision: u64::MAX,
            grant_revision: Some(0),
            replay_principal: Some("".into()),
        },
        r#"{"authority_id":"","policy_revision":18446744073709551615,"grant_revision":0,"replay_principal":""}"#,
        r#"AgentAuthorizationRevision { authority_id: "", policy_revision: 18446744073709551615, grant_revision: Some(0), replay_principal: Some("") }"#,
    );
}

#[test]
fn deliverables_have_strict_kind_and_distinct_payloads() {
    use DeliverableResource::*;
    let artifact = AgentArtifact { id: " A ".into() };
    let document = Document {
        id: " A ".into(),
        revision: 7,
    };
    let file = LiveFile { path: " A ".into() };
    let json = r#"{"kind":"agent_artifact","id":" A "}"#;
    wire(artifact.clone(), json, r#"AgentArtifact { id: " A " }"#);
    fields::<DeliverableResource>(json, "", &[("id", json!("A"))], &[]);
    wrong_labels::<DeliverableResource>(
        json,
        "kind",
        "agent_artifact",
        &["AgentArtifact", "artifact"],
    );

    let json = r#"{"kind":"document","id":" A ","revision":7}"#;
    wire(
        document.clone(),
        json,
        r#"Document { id: " A ", revision: 7 }"#,
    );
    fields::<DeliverableResource>(json, "", &[("id", json!("A")), ("revision", json!(8))], &[]);
    wrong_labels::<DeliverableResource>(json, "kind", "document", &["Document", "doc"]);

    let json = r#"{"kind":"live_file","path":" A "}"#;
    wire(file.clone(), json, r#"LiveFile { path: " A " }"#);
    fields::<DeliverableResource>(json, "", &[("path", json!("A"))], &[]);
    wrong_labels::<DeliverableResource>(json, "kind", "live_file", &["LiveFile", "file"]);
    assert_ne!(artifact, document);
    assert_ne!(file, document);
    assert_ne!(file, artifact);
    for invalid in [
        r#"{"type":"live_file","path":"a"}"#,
        r#"{"kind":"agent_artifact","id":"a","revision":0}"#,
        r#"{"kind":"document","id":"a","revision":-1}"#,
        r#"{"kind":"document","id":"a","revision":18446744073709551616}"#,
        r#"{"kind":"live_file","id":"a"}"#,
        r#"{"kind":"live_file","file_path":"example.txt"}"#,
    ] {
        rejects::<DeliverableResource>(invalid);
    }
    for n in [0, u64::MAX] {
        let value = Document {
            id: String::new(),
            revision: n,
        };
        let json = format!(r#"{{"kind":"document","id":"","revision":{n}}}"#);
        assert_eq!(serde_json::to_string(&value).unwrap(), json);
        assert_eq!(
            serde_json::from_str::<DeliverableResource>(&json).unwrap(),
            value
        );
    }
}

#[test]
fn attachment_fields_stay_opaque() {
    let reference = AgentAttachmentReference {
        id: " A ".into(),
        sha256: " AbC ".into(),
        media_type: "Text/Plain".into(),
        size_bytes: 9,
    };
    let changes = [
        ("id", json!("A")),
        ("sha256", json!("abc")),
        ("media_type", json!("text/plain")),
        ("size_bytes", json!(10)),
    ];
    let json = r#"{"id":" A ","sha256":" AbC ","media_type":"Text/Plain","size_bytes":9}"#;
    wire(
        reference.clone(),
        json,
        r#"AgentAttachmentReference { id: " A ", sha256: " AbC ", media_type: "Text/Plain", size_bytes: 9 }"#,
    );
    fields::<AgentAttachmentReference>(json, "", &changes, &[]);
    for invalid in [
        r#"{"id":"a","hash":"x","media_type":"m","size_bytes":1}"#,
        r#"{"id":"a","sha256":"x","mime_type":"m","size_bytes":1}"#,
        r#"{"id":"a","sha256":"x","media_type":"m","size":1}"#,
        r#"{"id":"a","sha256":"x","media_type":"m","size_bytes":-1}"#,
        r#"{"id":"a","sha256":"x","media_type":"m","size_bytes":18446744073709551616}"#,
    ] {
        rejects::<AgentAttachmentReference>(invalid);
    }
    for n in [0, u64::MAX] {
        let json = format!(r#"{{"id":"","sha256":"","media_type":"","size_bytes":{n}}}"#);
        let value = AgentAttachmentReference {
            id: String::new(),
            sha256: String::new(),
            media_type: String::new(),
            size_bytes: n,
        };
        assert_eq!(serde_json::to_string(&value).unwrap(), json);
        assert_eq!(
            serde_json::from_str::<AgentAttachmentReference>(&json).unwrap(),
            value
        );
    }
}

#[test]
fn content_tags_keep_text_and_nested_events_distinct() {
    let text = AgentContent::Text {
        text: " A\n雪 ".into(),
    };
    let json = r#"{"type":"text","text":" A\n雪 "}"#;
    wire(text.clone(), json, r#"Text { text: " A\n雪 " }"#);
    fields::<AgentContent>(json, "", &[("text", json!("A\n雪"))], &[]);
    wrong_labels::<AgentContent>(json, "type", "text", &["Text", "message"]);
    rejects::<AgentContent>(r#"{"kind":"text","text":"a"}"#);
    rejects::<AgentContent>(r#"{"type":"text","content":"a"}"#);
    let context = ExternalEventContext {
        provider_conversation_id: Some("P".into()),
        source_id: "S".into(),
        conversation_id: "C".into(),
        event_id: "E".into(),
        reference: " R ".into(),
        payload: json!({"extra":[false,null,{"n":4}]}),
    };
    let event = AgentContent::ExternalEvent { context };
    let json = r#"{"type":"external_event","context":{"provider_conversation_id":"P","source_id":"S","conversation_id":"C","event_id":"E","reference":" R ","payload":{"extra":[false,null,{"n":4}]}}}"#;
    wire(
        event.clone(),
        json,
        r#"ExternalEvent { context: ExternalEventContext { provider_conversation_id: Some("P"), source_id: "S", conversation_id: "C", event_id: "E", reference: " R ", payload: Object {"extra": Array [Bool(false), Null, Object {"n": Number(4)}]} } }"#,
    );
    fields::<AgentContent>(
        json,
        "",
        &[(
            "context",
            json!({"provider_conversation_id":"P","source_id":"S","conversation_id":"C","event_id":"E","reference":"R","payload":{"extra":[false,null,{"n":4}]}}),
        )],
        &[],
    );
    fields::<AgentContent>(
        json,
        "/context",
        &event_changes(),
        &["provider_conversation_id"],
    );
    wrong_labels::<AgentContent>(json, "type", "external_event", &["ExternalEvent", "event"]);
    let attachment = AgentContent::Attachment {
        reference: AgentAttachmentReference {
            id: " A ".into(),
            sha256: " B ".into(),
            media_type: "Text/Plain".into(),
            size_bytes: 8,
        },
    };
    let json = r#"{"type":"attachment","reference":{"id":" A ","sha256":" B ","media_type":"Text/Plain","size_bytes":8}}"#;
    wire(
        attachment.clone(),
        json,
        r#"Attachment { reference: AgentAttachmentReference { id: " A ", sha256: " B ", media_type: "Text/Plain", size_bytes: 8 } }"#,
    );
    fields::<AgentContent>(
        json,
        "",
        &[(
            "reference",
            json!({"id":"A","sha256":" B ","media_type":"Text/Plain","size_bytes":8}),
        )],
        &[],
    );
    fields::<AgentContent>(
        json,
        "/reference",
        &[
            ("id", json!("A")),
            ("sha256", json!("b")),
            ("media_type", json!("text/plain")),
            ("size_bytes", json!(9)),
        ],
        &[],
    );
    wrong_labels::<AgentContent>(json, "type", "attachment", &["Attachment", "file"]);
    assert_ne!(text, event);
    assert_ne!(event, attachment);
    assert_ne!(text, attachment);
}

fn event_changes() -> [(&'static str, Value); 6] {
    [
        ("provider_conversation_id", json!("p")),
        ("source_id", json!("s")),
        ("conversation_id", json!("c")),
        ("event_id", json!("e")),
        ("reference", json!("R")),
        ("payload", json!({"extra":[false,null,{"n":5}]})),
    ]
}

#[test]
fn event_context_preserves_provider_and_payload_independently() {
    let json = r#"{"provider_conversation_id":"P","source_id":"S","conversation_id":"C","event_id":"E","reference":" R ","payload":{"extra":[false,null,{"n":4}]}}"#;
    wire(
        ExternalEventContext {
            provider_conversation_id: Some("P".into()),
            source_id: "S".into(),
            conversation_id: "C".into(),
            event_id: "E".into(),
            reference: " R ".into(),
            payload: json!({"extra":[false,null,{"n":4}]}),
        },
        json,
        r#"ExternalEventContext { provider_conversation_id: Some("P"), source_id: "S", conversation_id: "C", event_id: "E", reference: " R ", payload: Object {"extra": Array [Bool(false), Null, Object {"n": Number(4)}]} }"#,
    );
    fields::<ExternalEventContext>(json, "", &event_changes(), &["provider_conversation_id"]);
    let omitted = r#"{"source_id":"S","conversation_id":"C","event_id":"E","reference":" R ","payload":{"extra":[false,null,{"n":4}]}}"#;
    let null = r#"{"provider_conversation_id":null,"source_id":"S","conversation_id":"C","event_id":"E","reference":" R ","payload":{"extra":[false,null,{"n":4}]}}"#;
    for input in [omitted, null] {
        let context = serde_json::from_str::<ExternalEventContext>(input).unwrap();
        assert_eq!(context.provider_conversation_id, None);
        assert_eq!(context.conversation_id, "C");
        assert_eq!(context.validate(), Ok(()));
        assert_eq!(serde_json::to_string(&context).unwrap(), omitted);
        let json = format!(r#"{{"type":"external_event","context":{input}}}"#);
        let content = serde_json::from_str::<AgentContent>(&json).unwrap();
        assert_eq!(content, AgentContent::ExternalEvent { context });
        assert_eq!(
            serde_json::to_string(&content).unwrap(),
            format!(r#"{{"type":"external_event","context":{omitted}}}"#)
        );
    }
    rejects::<ExternalEventContext>(
        r#"{"source_id":"S","conversation_id":"C","event_id":"E","reference":"R","payload":{},"provider_id":"P"}"#,
    );
    let context: ExternalEventContext = serde_json::from_str(
        r#"{"source_id":"S","conversation_id":"C","event_id":"E","reference":"R","payload":null}"#,
    )
    .unwrap();
    assert_eq!(context.payload, Value::Null);
    assert!(context.validate().is_err());
}

#[test]
fn event_payload_preserves_float_roundtrip_precision() {
    let input = concat!(
        r#"{"source_id":"S","conversation_id":"C","event_id":"E","reference":"R","#,
        r#""payload":{"decimal":51.248178375505404}}"#,
    );
    let event: ExternalEventContext = serde_json::from_str(input).unwrap();
    assert_eq!(
        event.payload["decimal"].as_f64().unwrap().to_bits(),
        51.248_178_375_505_404_f64.to_bits()
    );
    assert_eq!(serde_json::to_string(&event).unwrap(), input);
    assert_eq!(event.validate(), Ok(()));
}

#[test]
fn input_preserves_text_and_selects_earliest_event() {
    use cma_conversation_types::sandbox::agent_io::AgentInput;
    use serde_json::json;

    let text = AgentInput::text("  hello\n雪  ");
    assert_eq!(
        serde_json::to_value(&text).unwrap(),
        json!({"content": [{"type": "text", "text": "  hello\n雪  "}]})
    );
    assert_eq!(text.external_event(), None);

    let mut input: AgentInput = serde_json::from_value(json!({
        "content": [
            {"type": "text", "text": "ordinary"},
            {"type": "external_event", "context": {
                "source_id": "s1", "conversation_id": "c", "event_id": "first",
                "reference": "r1", "payload": {"position": 1}
            }},
            {"type": "external_event", "context": {
                "source_id": "s2", "conversation_id": "c", "event_id": "second",
                "reference": "r2", "payload": {"position": 2}
            }}
        ]
    }))
    .unwrap();
    let AgentContent::ExternalEvent { context } = &input.content[1] else {
        panic!("expected the first stored event");
    };
    assert!(std::ptr::eq(input.external_event().unwrap(), context));
    assert_eq!(input.external_event().unwrap().event_id, "first");
    input.content.remove(1);
    assert_eq!(input.external_event().unwrap().event_id, "second");
    input.content.clear();
    assert_eq!(input.external_event(), None);
}

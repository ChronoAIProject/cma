use crate::{cloned, copied, rejects, spellings, wire};
use cma_conversation_types::sandbox::{
    agent_io::{
        AgentResponseStatus, AgentSourceKind, GUILD_LAUNCH_AUTHORITY_PREFIX,
        MAX_EXTERNAL_EVENT_BYTES, STARTUP_COMMAND_AUTHORITY_PREFIX,
    },
    AgentApprovalDecision, AgentOperationKind,
};
use cma_conversation_types::ConversationValueError;
use serde::{
    de::value::U32Deserializer,
    de::DeserializeOwned,
    ser::{Error as _, Impossible, SerializeStruct},
    Serialize, Serializer,
};
use std::{error::Error, fmt::Debug};

fn labels<T: Serialize + DeserializeOwned + Debug + Copy + Eq>(
    name: &'static str,
    cases: &[(T, &'static str, &str)],
) {
    for (index, &(value, label, debug)) in cases.iter().enumerate() {
        wire(value, &format!(r#""{label}""#), debug);
        assert_eq!(copied(&value), value);
        let variant_index = u32::try_from(index).unwrap();
        value
            .serialize(SerdeName::UnitVariant {
                name,
                index: variant_index,
                label,
            })
            .unwrap();
        let number = U32Deserializer::<serde::de::value::Error>::new(variant_index);
        assert_eq!(T::deserialize(number).unwrap(), value);
        assert_eq!(
            serde_json::from_str::<T>(&format!(r#"{{"{label}":null}}"#)).unwrap(),
            value
        );
        rejects::<T>(&format!(r#"{{"{label}":false}}"#));
        rejects::<T>(&format!(r#"{{"{label}":null,"extra":1}}"#));
        rejects::<T>(&index.to_string());
        for wrong in spellings(label).iter().map(String::as_str).chain([debug]) {
            if wrong != label {
                rejects::<T>(&format!(r#""{wrong}""#));
            }
        }
        for (other_index, (other, _, _)) in cases.iter().enumerate() {
            assert_eq!(value == *other, index == other_index);
        }
    }
    let invalid = U32Deserializer::<serde::de::value::Error>::new(cases.len() as u32);
    assert!(T::deserialize(invalid).is_err());
    for invalid in ["null", "false", "[]", "{}", r#""""#, r#""unknown""#] {
        rejects::<T>(invalid);
    }
}

#[test]
fn approval_labels_and_const_strings() {
    use AgentApprovalDecision::*;
    labels(
        "AgentApprovalDecision",
        &[
            (Allow, "allow", "Allow"),
            (Deny, "deny", "Deny"),
            (Abort, "abort", "Abort"),
        ],
    );
    const NAMES: [&str; 3] = [Allow.as_str(), Deny.as_str(), Abort.as_str()];
    assert_eq!(NAMES, ["allow", "deny", "abort"]);
    rejects::<AgentApprovalDecision>(r#""approve""#);
    rejects::<AgentApprovalDecision>(r#""reject""#);
}

#[test]
fn operation_labels_and_indices() {
    use AgentOperationKind::*;
    labels(
        "AgentOperationKind",
        &[
            (SendMessage, "send_message", "SendMessage"),
            (Steer, "steer", "Steer"),
            (Interrupt, "interrupt", "Interrupt"),
            (AnswerApproval, "answer_approval", "AnswerApproval"),
            (UpdateSettings, "update_settings", "UpdateSettings"),
            (RefreshContext, "refresh_context", "RefreshContext"),
        ],
    );
    assert_eq!(
        [
            SendMessage,
            Steer,
            Interrupt,
            AnswerApproval,
            UpdateSettings,
            RefreshContext
        ]
        .map(AgentOperationKind::wire_tag),
        [
            "send_message",
            "steer",
            "interrupt",
            "answer_approval",
            "update_settings",
            "refresh_context"
        ]
    );
    rejects::<AgentOperationKind>(r#""message""#);
    rejects::<AgentOperationKind>(r#""cancel""#);
}

#[test]
fn source_labels_and_indices() {
    use AgentSourceKind::*;
    labels(
        "AgentSourceKind",
        &[
            (UserInterface, "user_interface", "UserInterface"),
            (Api, "api", "Api"),
            (Trigger, "trigger", "Trigger"),
            (Onboarding, "onboarding", "Onboarding"),
            (Channel, "channel", "Channel"),
        ],
    );
    rejects::<AgentSourceKind>(r#""ui""#);
    rejects::<AgentSourceKind>(r#""API""#);
}

#[test]
fn first_message_uses_the_retained_actor_and_source() {
    use cma_conversation_types::sandbox::agent_io::is_first_message;
    use cma_types::{resource_access::ResourceActor, LaunchId, SubjectId};
    use AgentSourceKind::*;

    let subject = SubjectId::new("owner");
    let actors = [
        ResourceActor::Human {
            subject: subject.clone(),
        },
        ResourceActor::Api {
            subject: subject.clone(),
            delegation_id: Some("delegation".into()),
        },
        ResourceActor::Trigger {
            subject,
            launch_id: LaunchId("launch".into()),
        },
        ResourceActor::Channel {
            bridge_id: "bridge".into(),
            grant_id: "grant".into(),
            platform: "platform".into(),
            chat_id: "chat".into(),
            sender_id: "sender".into(),
        },
    ];
    let sources = [UserInterface, Api, Trigger, Onboarding, Channel];
    let expected = [
        [false, false, true, true, false],
        [false, false, true, true, false],
        [true, true, true, true, true],
        [false, false, true, true, false],
    ];
    for (actor, row) in actors.iter().zip(expected) {
        assert_eq!(sources.map(|source| is_first_message(actor, source)), row);
    }
}

#[test]
fn response_labels_and_const_terminality() {
    use AgentResponseStatus::*;
    labels(
        "AgentResponseStatus",
        &[
            (Queued, "queued", "Queued"),
            (InProgress, "in_progress", "InProgress"),
            (WaitingAction, "waiting_action", "WaitingAction"),
            (Completed, "completed", "Completed"),
            (Failed, "failed", "Failed"),
            (Cancelled, "cancelled", "Cancelled"),
        ],
    );
    const TERMINAL: [bool; 6] = [
        Queued.is_terminal(),
        InProgress.is_terminal(),
        WaitingAction.is_terminal(),
        Completed.is_terminal(),
        Failed.is_terminal(),
        Cancelled.is_terminal(),
    ];
    assert_eq!(TERMINAL, [false, false, false, true, true, true]);
    rejects::<AgentResponseStatus>(r#""canceled""#);
    rejects::<AgentResponseStatus>(r#""waiting_for_action""#);
}

#[test]
fn public_constants_and_error_text() {
    const PREFIXES: [&str; 2] = [
        STARTUP_COMMAND_AUTHORITY_PREFIX,
        GUILD_LAUNCH_AUTHORITY_PREFIX,
    ];
    const LIMIT: usize = MAX_EXTERNAL_EVENT_BYTES;
    assert_eq!(PREFIXES, ["agent-startup:", "guild-launch:"]);
    assert_eq!(LIMIT, 1_048_576);

    use ConversationValueError::InvalidRequest;
    let error = InvalidRequest(" Bad ID: 雪 ".into());
    let copy = cloned(&error);
    assert_eq!(copy, InvalidRequest(" Bad ID: 雪 ".into()));
    assert_ne!(error, InvalidRequest("Other ID".into()));
    assert_eq!(format!("{copy:?}"), r#"InvalidRequest(" Bad ID: 雪 ")"#);
    assert_eq!(error.to_string(), "agent request is invalid:  Bad ID: 雪 ");
    assert!(Error::source(&error).is_none());
}

pub(super) fn assert_serialized_struct_name(value: &impl Serialize, name: &'static str) {
    value.serialize(SerdeName::Struct(name)).unwrap();
}

enum SerdeName {
    UnitVariant {
        name: &'static str,
        index: u32,
        label: &'static str,
    },
    Struct(&'static str),
}

struct IgnoreFields;

impl SerializeStruct for IgnoreFields {
    type Ok = ();
    type Error = serde_json::Error;

    fn serialize_field<T: ?Sized + Serialize>(
        &mut self,
        _: &'static str,
        _: &T,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    fn end(self) -> Result<(), Self::Error> {
        Ok(())
    }
}

macro_rules! unexpected_serialization {
    ($($method:ident($($argument:ident: $ty:ty),*) -> $out:ty),* $(,)?) => {
        $(
            fn $method(self, $($argument: $ty),*) -> Result<$out, Self::Error> {
                $(let _ = $argument;)*
                Err(serde::ser::Error::custom(concat!("unexpected ", stringify!($method))))
            }
        )*
    };
}

impl Serializer for SerdeName {
    type Ok = ();
    type Error = serde_json::Error;
    type SerializeSeq = Impossible<(), Self::Error>;
    type SerializeTuple = Impossible<(), Self::Error>;
    type SerializeTupleStruct = Impossible<(), Self::Error>;
    type SerializeTupleVariant = Impossible<(), Self::Error>;
    type SerializeMap = Impossible<(), Self::Error>;
    type SerializeStruct = IgnoreFields;
    type SerializeStructVariant = Impossible<(), Self::Error>;

    fn serialize_unit_variant(
        self,
        name: &'static str,
        index: u32,
        label: &'static str,
    ) -> Result<(), Self::Error> {
        let Self::UnitVariant {
            name: expected_name,
            index: expected_index,
            label: expected_label,
        } = self
        else {
            return Err(Self::Error::custom("fixture expects a Serde struct"));
        };
        assert_eq!(name, expected_name);
        assert_eq!(index, expected_index);
        assert_eq!(label, expected_label);
        Ok(())
    }

    fn serialize_struct(
        self,
        name: &'static str,
        _: usize,
    ) -> Result<Self::SerializeStruct, Self::Error> {
        let Self::Struct(expected_name) = self else {
            return Err(Self::Error::custom("fixture expects a Serde unit variant"));
        };
        assert_eq!(name, expected_name);
        Ok(IgnoreFields)
    }

    unexpected_serialization! {
        serialize_bool(value: bool) -> (),
        serialize_i8(value: i8) -> (),
        serialize_i16(value: i16) -> (),
        serialize_i32(value: i32) -> (),
        serialize_i64(value: i64) -> (),
        serialize_u8(value: u8) -> (),
        serialize_u16(value: u16) -> (),
        serialize_u32(value: u32) -> (),
        serialize_u64(value: u64) -> (),
        serialize_f32(value: f32) -> (),
        serialize_f64(value: f64) -> (),
        serialize_char(value: char) -> (),
        serialize_str(value: &str) -> (),
        serialize_bytes(value: &[u8]) -> (),
        serialize_none() -> (),
        serialize_unit() -> (),
        serialize_unit_struct(name: &'static str) -> (),
        serialize_seq(len: Option<usize>) -> Self::SerializeSeq,
        serialize_tuple(len: usize) -> Self::SerializeTuple,
        serialize_tuple_struct(name: &'static str, len: usize) -> Self::SerializeTupleStruct,
        serialize_tuple_variant(name: &'static str, index: u32, label: &'static str, len: usize) -> Self::SerializeTupleVariant,
        serialize_map(len: Option<usize>) -> Self::SerializeMap,
        serialize_struct_variant(name: &'static str, index: u32, label: &'static str, len: usize) -> Self::SerializeStructVariant,
    }

    fn serialize_some<T: ?Sized + Serialize>(self, _: &T) -> Result<(), Self::Error> {
        Err(serde::ser::Error::custom("unexpected Some"))
    }

    fn serialize_newtype_struct<T: ?Sized + Serialize>(
        self,
        _: &'static str,
        _: &T,
    ) -> Result<(), Self::Error> {
        Err(serde::ser::Error::custom("unexpected newtype struct"))
    }

    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: &T,
    ) -> Result<(), Self::Error> {
        Err(serde::ser::Error::custom("unexpected newtype variant"))
    }
}

#[test]
fn first_message_origin_preserves_actor_and_source_rules() {
    use cma_conversation_types::sandbox::agent_io::is_first_message as first_message_origin;
    use cma_types::{resource_access::ResourceActor, LaunchId, SubjectId};

    let subject = SubjectId::new("example-owner");
    let actors = [
        (ResourceActor::Human { subject: subject.clone() }, false),
        (ResourceActor::Api { subject: subject.clone(), delegation_id: None }, false),
        (ResourceActor::Trigger { subject, launch_id: LaunchId("lch_example".into()) }, true),
        (ResourceActor::Channel {
            bridge_id: "bridge".into(), grant_id: "grant".into(), platform: "channel".into(),
            chat_id: "chat".into(), sender_id: "sender".into(),
        }, false),
    ];
    for (actor, trigger_actor) in actors {
        for (source, expected) in [
            (AgentSourceKind::UserInterface, trigger_actor),
            (AgentSourceKind::Api, trigger_actor),
            (AgentSourceKind::Trigger, true),
            (AgentSourceKind::Onboarding, true),
            (AgentSourceKind::Channel, trigger_actor),
        ] {
            assert_eq!(first_message_origin(&actor, source), expected, "{actor:?} {source:?}");
        }
    }
}

use std::cell::Cell;
use std::fmt;

use cma_conversation_types::sandbox::agent_io::{
    AgentAuthorizationRevision, AgentResponseStatus, AgentSourceKind,
};
use cma_conversation_types::sandbox::{AgentApprovalDecision, AgentOperationKind};
use cma_conversation_types::ConversationValueError;
use serde::de::{self, value::U32Deserializer, DeserializeOwned, Visitor};
use serde::{Serialize, Serializer};

#[test]
fn replay_principal_checks_less_common_unicode_whitespace() {
    let mut authority = AgentAuthorizationRevision {
        authority_id: "synthetic".into(),
        policy_revision: 0,
        grant_revision: None,
        replay_principal: None,
    };
    for (value, expected) in [
        ("left\u{2001}right", false),
        ("left\u{2002}right", false),
        ("left\u{2004}right", false),
        ("left\u{2005}right", false),
        ("left\u{2006}right", false),
        ("left\u{2007}right", false),
        ("left\u{2008}right", false),
        ("left\u{2009}right", false),
        ("left\u{200c}right", true),
        ("left\u{2060}right", true),
    ] {
        authority.replay_principal = Some(value.into());
        assert_eq!(authority.valid_replay_principal(), expected, "{value:?}");
    }
}

struct CountingValue {
    calls: Cell<usize>,
    value: u8,
}

impl CountingValue {
    fn new(value: u8) -> Self {
        Self {
            calls: Cell::new(0),
            value,
        }
    }
}

impl Serialize for CountingValue {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.calls.set(self.calls.get() + 1);
        serializer.serialize_u8(self.value)
    }
}

#[test]
fn selected_serializer_is_called_once_even_when_both_can_succeed() {
    let mut authority = AgentAuthorizationRevision {
        authority_id: "synthetic".into(),
        policy_revision: 0,
        grant_revision: None,
        replay_principal: None,
    };
    let legacy = CountingValue::new(17);
    let principal = CountingValue::new(91);

    authority.scope_digest(&legacy, &principal);
    assert_eq!((legacy.calls.get(), principal.calls.get()), (1, 0));

    authority.replay_principal = Some("synthetic-principal".into());
    authority.scope_digest(&legacy, &principal);
    assert_eq!((legacy.calls.get(), principal.calls.get()), (1, 1));

    authority.replay_principal = Some(String::new());
    authority.scope_digest(&legacy, &principal);
    assert_eq!((legacy.calls.get(), principal.calls.get()), (1, 2));
}

struct EnumSchema {
    name: &'static str,
    variants: &'static [&'static str],
    index: u32,
}

impl<'de> de::Deserializer<'de> for EnumSchema {
    type Error = de::value::Error;

    fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Self::Error> {
        Err(de::Error::custom("fixture expects a Serde enum"))
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        name: &'static str,
        variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        assert_eq!(name, self.name);
        assert_eq!(variants, self.variants);
        de::Deserializer::deserialize_enum(
            U32Deserializer::new(self.index),
            name,
            variants,
            visitor,
        )
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf option unit unit_struct newtype_struct seq tuple tuple_struct
        map struct identifier ignored_any
    }
}

fn check_schema<T: DeserializeOwned + fmt::Debug + Eq>(
    name: &'static str,
    variants: &'static [&'static str],
    final_variant: T,
) {
    let actual = T::deserialize(EnumSchema {
        name,
        variants,
        index: u32::try_from(variants.len() - 1).unwrap(),
    })
    .unwrap();
    assert_eq!(actual, final_variant);
}

#[test]
fn fieldless_enums_report_their_serde_schema_to_external_deserializers() {
    check_schema(
        "AgentApprovalDecision",
        &["allow", "deny", "abort"],
        AgentApprovalDecision::Abort,
    );
    check_schema(
        "AgentOperationKind",
        &[
            "send_message",
            "steer",
            "interrupt",
            "answer_approval",
            "update_settings",
            "refresh_context",
        ],
        AgentOperationKind::RefreshContext,
    );
    check_schema(
        "AgentResponseStatus",
        &[
            "queued",
            "in_progress",
            "waiting_action",
            "completed",
            "failed",
            "cancelled",
        ],
        AgentResponseStatus::Cancelled,
    );
    check_schema(
        "AgentSourceKind",
        &["user_interface", "api", "trigger", "onboarding", "channel"],
        AgentSourceKind::Channel,
    );
}

#[test]
fn value_error_display_keeps_its_full_message_with_format_flags() {
    let error = ConversationValueError::InvalidRequest("  detail/雪  ".into());
    let message = "agent request is invalid:   detail/雪  ";
    assert_eq!(format!("{error:*>90}"), message);
    assert_eq!(format!("{error:.3}"), message);
}

#[test]
fn replay_principal_alone_has_a_trailing_sequence_default() {
    for (sequence, principal) in [
        (r#"["scope",42,17]"#, None),
        (r#"["scope",42,17,null]"#, None),
        (r#"["scope",42,17,"replay"]"#, Some("replay")),
    ] {
        let auth: AgentAuthorizationRevision = serde_json::from_str(sequence).unwrap();
        assert_eq!(auth.authority_id, "scope");
        assert_eq!(auth.policy_revision, 42);
        assert_eq!(auth.grant_revision, Some(17));
        assert_eq!(auth.replay_principal.as_deref(), principal);
    }

    assert!(serde_json::from_str::<AgentAuthorizationRevision>(r#"["scope",42]"#).is_err());
    let explicit: AgentAuthorizationRevision =
        serde_json::from_str(r#"["scope",42,null]"#).unwrap();
    assert_eq!(explicit.grant_revision, None);
    assert_eq!(explicit.replay_principal, None);
}

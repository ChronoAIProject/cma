use cma_conversation_types::sandbox::{agent_io::AgentAuthorizationRevision, AgentOperationKind};
use cma_types::AgentId;
use serde::{Serialize, Serializer};
use serde_json::json;
use std::cell::Cell;

fn authority() -> AgentAuthorizationRevision {
    AgentAuthorizationRevision {
        authority_id: "authority-a".into(),
        policy_revision: 1,
        grant_revision: Some(3),
        replay_principal: None,
    }
}

#[test]
fn principal_accepts_absence_and_one_to_256_clean_utf8_bytes() {
    let mut auth = authority();
    assert!(auth.valid_replay_principal());
    for value in [
        "!".into(),
        "~".into(),
        "雪".into(),
        "A:b/é".into(),
        "\u{200b}".into(),
        "a".repeat(255),
        "a".repeat(256),
        "é".repeat(128),
        "🦊".repeat(64),
        format!("{}雪", "a".repeat(253)),
    ] {
        auth.replay_principal = Some(value);
        assert!(auth.valid_replay_principal(), "{:?}", auth.replay_principal);
    }
    for value in [
        String::new(),
        "a".repeat(257),
        "é".repeat(129),
        format!("{}雪", "a".repeat(254)),
        format!("{}🦊", "a".repeat(253)),
        format!("{} ", "a".repeat(255)),
        format!("{}\0", "a".repeat(255)),
    ] {
        auth.replay_principal = Some(value);
        assert!(
            !auth.valid_replay_principal(),
            "{:?}",
            auth.replay_principal
        );
    }
}

#[test]
fn principal_rejects_control_and_whitespace_at_every_position() {
    let mut auth = authority();
    for ch in ('\0'..='\u{1f}').chain('\u{7f}'..='\u{9f}').chain([
        ' ', '\u{a0}', '\u{1680}', '\u{2000}', '\u{2003}', '\u{200a}', '\u{2028}', '\u{2029}',
        '\u{202f}', '\u{205f}', '\u{3000}',
    ]) {
        for value in [
            ch.to_string(),
            format!("{ch}A"),
            format!("A{ch}B"),
            format!("A{ch}"),
        ] {
            auth.replay_principal = Some(value);
            assert!(!auth.valid_replay_principal(), "{ch:?}");
        }
    }
}

#[test]
fn scopes_pin_every_operation_in_both_namespaces() {
    use AgentOperationKind::*;
    let agent = AgentId("agent".into());
    let legacy = authority();
    let stable = AgentAuthorizationRevision {
        replay_principal: Some("principal-a".into()),
        ..authority()
    };
    // SHA-256 of the literal UTF-8 JSON arrays, computed independently.
    for (kind, old, new) in [
        (
            SendMessage,
            "90484d3f4e258d31ae7716dcdd2400a811ce4450c48ed3a144122fd2e97bb157",
            "891d7475499a5f7f0dc9b28d29a9339deed14d258313b24c2b9cca9e7cf66129",
        ),
        (
            Steer,
            "f8daa811fc3cf0ec859db624c4e291a262c897d081f3d84e82b9941b69e63ba0",
            "90380897f5962d199813c55368fc07f15b2932692fb6b256f2474fa7ad0fadfb",
        ),
        (
            Interrupt,
            "cbb1da9dcca301687cb3bfc05edafa54e55f5d7eaf707155939148d75800a8b3",
            "13cfdecdebef4f6e550f36c1eaf70f8eb2ba2135de59dc25b00bd19990efb5f2",
        ),
        (
            AnswerApproval,
            "8a6cc1c0057fa8ec6f60bb41084e39de95d41eedf899266f1e4f8c190a834d47",
            "46946f06844a319dfe9d34bd1aca1323cf1309c9e5719eb122677c956af36897",
        ),
        (
            UpdateSettings,
            "daa552eef5beae36bef9e9ab371a82197df77fa19f07d91d73eec5b4d19f2f6d",
            "5060f79e57b32dc11b09e1afa56b88d8231c8df2a93234dff4dbad6c9fcbfab6",
        ),
        (
            RefreshContext,
            "158dceab57ec075b02e3f062cf3ea17379fe45b9c591f63fbcb203fd5b93afca",
            "316f65655a6271147d1333ae82a5c6abaf08ac7aafb06f163aa7d9c9f9a5526f",
        ),
    ] {
        assert_eq!(legacy.idempotency_scope(&agent, kind), old);
        assert_eq!(stable.idempotency_scope(&agent, kind), new);
    }
}

#[test]
fn scope_changes_with_the_selected_identity_and_agent_only() {
    let kind = AgentOperationKind::SendMessage;
    let agent = AgentId("agent".into());
    let other = AgentId("agent-2".into());
    let mut auth = authority();
    for (policy, grant) in [
        (1, Some(3)),
        (2, Some(3)),
        (1, Some(4)),
        (1, None),
        (u64::MAX, Some(0)),
    ] {
        auth.policy_revision = policy;
        auth.grant_revision = grant;
        auth.replay_principal = None;
        auth.authority_id = "authority-a".into();
        assert_eq!(
            auth.idempotency_scope(&agent, kind),
            "90484d3f4e258d31ae7716dcdd2400a811ce4450c48ed3a144122fd2e97bb157"
        );
        assert_eq!(
            auth.idempotency_scope(&other, kind),
            "87adaac0e3bfdeff1472670567b56e499f500002e42167aa0231b5e4c50e8d49"
        );
        auth.authority_id = "authority-b".into();
        assert_eq!(
            auth.idempotency_scope(&agent, kind),
            "51d832d2e5f47e211279b764f3c6355b3192af24e037bcc189819df60c296749"
        );
        auth.replay_principal = Some("principal-a".into());
        for identity in ["authority-a", "authority-b", "principal-a", ""] {
            auth.authority_id = identity.into();
            assert_eq!(
                auth.idempotency_scope(&agent, kind),
                "891d7475499a5f7f0dc9b28d29a9339deed14d258313b24c2b9cca9e7cf66129"
            );
            assert_eq!(
                auth.idempotency_scope(&other, kind),
                "59e929ededbd4c463a1da0120c37731939268eac4fbab5b3137805703b792c12"
            );
        }
        auth.replay_principal = Some("principal-b".into());
        assert_eq!(
            auth.idempotency_scope(&agent, kind),
            "665a0acc848d813ba394df0fb7cf86306d59961e10dd92fbb79840dc8ca4ebca"
        );
        auth.replay_principal = None;
        auth.authority_id = "principal-a".into();
        assert_eq!(
            auth.idempotency_scope(&agent, kind),
            "d7b8eba2d66cb332ef00bbd2b96f6146d60de0e0b50d73595a146c619b81b153"
        );
    }
}

#[test]
fn scope_keeps_exact_bytes_and_distinguishes_delimiter_collisions() {
    let mut auth = authority();
    let kind = AgentOperationKind::Steer;
    let agent = AgentId(" Agent\"🦊 ".into());
    auth.authority_id = " Au:α ".into();
    assert_eq!(
        auth.idempotency_scope(&agent, kind),
        "76ddc2e3038a0d0ea9b0e58209ad54ab29b1a6e519019878773e7fa4e4903b65"
    );
    auth.replay_principal = Some("Pr/é".into());
    assert_eq!(
        auth.idempotency_scope(&agent, kind),
        "3aeb1dcae39e1db289f8922adcf5797677f652118cae2c642d45ad841d3b24b2"
    );
    auth.replay_principal = None;
    auth.authority_id = "a:b".into();
    assert_eq!(
        auth.idempotency_scope(&AgentId("c".into()), kind),
        "3e3fbe11fd52850811b8d83234f97bef90be0b3409fae67f196753c2cec5c498"
    );
    auth.authority_id = "a".into();
    assert_eq!(
        auth.idempotency_scope(&AgentId("b:c".into()), kind),
        "d29de6b1e7090ad25de4a26b6fe1d82a9102521205d1ce8c286459b59084bd4d"
    );
    auth.replay_principal = Some(String::new());
    assert!(!auth.valid_replay_principal());
    assert_eq!(
        auth.idempotency_scope(&AgentId("agent".into()), AgentOperationKind::SendMessage),
        "3a749dffc1b9ccefead81710e5dc5e912bd6d32a25d7109bd6b693a6f333c0a7"
    );
}

#[derive(Default)]
struct Unserializable {
    attempted: Cell<bool>,
}

impl Serialize for Unserializable {
    fn serialize<S: Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
        assert!(!self.attempted.replace(true), "scope serializer retried");
        Err(serde::ser::Error::custom("fixture refused serialization"))
    }
}

struct MustNotSerialize;

impl Serialize for MustNotSerialize {
    fn serialize<S: Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
        panic!("unselected scope serializer ran");
    }
}

#[test]
fn scope_digest_serializes_only_the_selected_value() {
    let mut auth = authority();
    let legacy = json!({"a":[null,1,2],"b":"雪"});
    let principal = ("scope", u64::MAX, json!({"z":false}));
    let rejected = Unserializable::default();
    let old = "1924a31094bba23523d6d8f612e3fd57edd5b8a60b0d8a33bc835081d7c83252";
    let new = "34024a901dc3d5cec83ebf31e0360e70424c22841e3e1f22e8253ad040b743b9";
    assert_eq!(auth.scope_digest(&legacy, &principal), old);
    assert_eq!(auth.scope_digest(&legacy, &rejected), old);
    auth.replay_principal = Some("P".into());
    assert_eq!(auth.scope_digest(&legacy, &principal), new);
    assert_eq!(auth.scope_digest(&rejected, &principal), new);
    auth.replay_principal = Some(String::new());
    assert_eq!(auth.scope_digest(&rejected, &principal), new);
    assert!(!rejected.attempted.get(), "unselected scope serializer ran");
}

#[test]
#[should_panic(
    expected = "typed idempotency scope is serializable: Error(\"fixture refused serialization\""
)]
fn scope_digest_reports_selected_legacy_serialization_failure() {
    authority().scope_digest(&Unserializable::default(), &MustNotSerialize);
}

#[test]
#[should_panic(
    expected = "typed idempotency scope is serializable: Error(\"fixture refused serialization\""
)]
fn scope_digest_reports_selected_principal_serialization_failure() {
    let mut auth = authority();
    auth.replay_principal = Some("P".into());
    auth.scope_digest(&MustNotSerialize, &Unserializable::default());
}

#[test]
fn retained_command_authority_preserves_namespace_and_suffix() {
    let mut auth = authority();
    for (text, grant) in [
        ("guild-launch:", Some("")),
        ("guild-launch:grant:é", Some("grant:é")),
        ("Guild-launch:grant", None),
        ("pre:guild-launch:grant", None),
        ("guild-launch", None),
    ] {
        auth.authority_id = text.into();
        assert_eq!(auth.has_guild_launch_authority(), grant.is_some(), "{text}");
        assert_eq!(auth.guild_launch_grant(), grant, "{text}");
        assert!(!auth.has_startup_command_authority(), "{text}");
    }

    let valid = "0123456789abcdef".repeat(4);
    for (suffix, valid_operation) in [
        (valid.as_str(), true),
        (&valid[..63], false),
        ("", false),
        (&format!("{valid}a"), false),
        (&format!("{}{suffix}", &valid[..63], suffix = "A"), false),
        (&format!("{}é", &valid[..62]), false),
    ] {
        auth.authority_id = format!("agent-startup:{suffix}");
        assert!(auth.has_startup_command_authority(), "{suffix}");
        assert_eq!(
            auth.startup_command_operation(),
            valid_operation.then_some(suffix),
            "{suffix}",
        );
        assert!(!auth.has_guild_launch_authority());
    }
    auth.authority_id = format!("prefix:agent-startup:{valid}");
    assert!(!auth.has_startup_command_authority());
    assert_eq!(auth.startup_command_operation(), None);
}

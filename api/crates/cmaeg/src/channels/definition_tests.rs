//! The service's own checks of a routed definition, which need the
//! authenticated owner and the key hashing the core does not know.
use super::{validate_consumer_keys, validate_definition, WriteFlags};
use cmaeg_core::{
    channel::{ChannelDefinition, CustomAuth, Secret, Sink, Source},
    ValidationError,
};

use crate::channels::routing_fixture;
use routing_fixture::{agent_key, definition, digest_of, routed, NYX, REVIEWER};

#[test]
fn new_channel_hmac_identifiers_match_the_public_field_boundaries() {
    for (id, valid) in [
        (String::new(), false),
        ("   ".into(), false),
        ("\u{3000}".into(), false),
        (" key".into(), false),
        ("key\u{a0}".into(), false),
        ("a".into(), true),
        ("key part".into(), true),
        ("界".repeat(170) + "ab", true),
        ("界".repeat(171), false),
    ] {
        let mut channel = definition(routed());
        channel.sources = vec![serde_json::from_value(serde_json::json!({
            "type":"custom","auth":{"type":"hmac","key_id":id}
        }))
        .unwrap()];
        channel.reply.sinks = vec![Sink::ResultWebhook {
            url: "https://example.test/result".into(),
            hmac_key_id: id.clone(),
        }];
        channel.secrets.hmac_secrets = vec![(id.clone(), Secret::new("Zml4dHVyZQ=="))];
        let check = |channel: &ChannelDefinition| {
            super::definition_sources::validate_hmac_identifiers(channel, None)
        };
        if valid {
            check(&channel).unwrap();
        } else {
            assert_eq!(
                check(&channel).unwrap_err().pointer,
                "/sources/0/auth/key_id"
            );
            channel.sources.clear();
            assert_eq!(
                check(&channel).unwrap_err().pointer,
                "/reply/sinks/0/hmac_key_id"
            );
            channel.reply.sinks.clear();
            assert_eq!(
                check(&channel).unwrap_err().pointer,
                "/credentials/hmac_secrets/0/key_id"
            );
        }
    }
}

#[test]
fn stored_whitespace_hmac_references_can_be_retained_or_corrected() {
    let mut saved = definition(routed());
    saved.sources = vec![serde_json::from_value(serde_json::json!({
        "type":"custom","auth":{"type":"hmac","key_id":" "}
    }))
    .unwrap()];
    saved.secrets.hmac_secrets = vec![(" ".into(), Secret::new("Zml4dHVyZQ=="))];
    let mut draft = saved.clone();
    let check = |next: &ChannelDefinition| {
        super::definition_sources::validate_hmac_identifiers(next, Some(&saved))
    };
    draft.name = "New name".into();
    check(&draft).unwrap();
    let Source::Custom {
        auth: CustomAuth::Hmac { key_id },
        ..
    } = &mut draft.sources[0]
    else {
        panic!("expected a Custom source");
    };
    *key_id = "fixed".into();
    draft.secrets.hmac_secrets[0].0 = "fixed".into();
    check(&draft).unwrap();
}

/// Validate as a writer behind the multi-consumer flag would; with the flag
/// off the write gate refuses every routed write before these checks run.
fn check(definition: &ChannelDefinition) -> Result<(), ValidationError> {
    let flags = WriteFlags {
        multi_consumer: true,
        ..WriteFlags::default()
    };
    validate_definition(None, definition, flags)
}

#[test]
fn a_routed_definition_owned_and_keyed_consistently_is_valid() {
    let routed = definition(routed());
    check(&routed).unwrap();
    validate_consumer_keys(&routed).unwrap();
}

#[test]
fn every_consumer_acts_for_the_channel_owner() {
    let mut value = routed();
    let profile = &mut value["routing"]["consumers"][1]["profile"];
    profile["metadata"]["owner"]["subject"] = "someone-else".into();
    let digest = digest_of(profile);
    value["routing"]["consumers"][1]["profile_digest"] = digest.into();
    assert_eq!(
        check(&definition(value)),
        Err(ValidationError::new(
            "/routing/consumers/1/profile/metadata/owner/subject",
            "must match the authenticated channel owner",
        ))
    );
}

#[test]
fn a_consumer_key_must_hash_to_its_public_hash() {
    let mut routed = definition(routed());
    let reviewer = &mut routed.secrets.consumer_keys[0];
    assert_eq!(reviewer.0.as_str(), REVIEWER);
    reviewer.1 = Secret::new("nyx_fixture_another_key");
    let mismatch = Err(ValidationError::new(
        "/routing/consumers/0/agent_key_hash",
        "does not match the consumer's agent key",
    ));
    assert_eq!(validate_consumer_keys(&routed), mismatch);
    assert_eq!(check(&routed), mismatch);
    // A consumer without a key is refused by the reader before this check.
    routed.secrets.consumer_keys[0].1 = Secret::new(agent_key(REVIEWER));
    routed
        .secrets
        .consumer_keys
        .retain(|(id, _)| id.as_str() != NYX);
    assert_eq!(
        validate_consumer_keys(&routed),
        Err(ValidationError::new(
            "/routing/consumers/1/agent_key_hash",
            "does not match the consumer's agent key",
        ))
    );
}

#[test]
fn a_legacy_definition_has_no_consumer_keys_to_check() {
    let mut value = routed();
    value.as_object_mut().unwrap().remove("routing");
    value["secrets"]
        .as_object_mut()
        .unwrap()
        .remove("consumer_keys");
    validate_consumer_keys(&definition(value)).unwrap();
}

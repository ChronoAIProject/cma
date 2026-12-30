use cma_gateway::{channel_authority::*, continuation_delivery::*, ChannelIdentity};
use vstd::prelude::*;

verus! {

pub fn check_continuation_delivery_plan(target: &str, notification: &str, text: &str) {
    let plan = continuation_delivery_plan(target, notification, text);
    let sample = continuation_delivery_plan("reply", "notice", "answer");
    assert(plan.target_prefix@ == "/v1/reply-targets/"@ && plan.target@ == target@
        && plan.target_suffix@ == "/messages"@
        && plan.idempotency_header@ == "idempotency-key"@
        && plan.idempotency_prefix@ == "actor-login:"@ && plan.notification@ == notification@
        && plan.text_field@ == "text"@ && plan.text@ == text@
        && sample.target@ == "reply"@ && sample.notification@ == "notice"@
        && sample.text@ == "answer"@); // checks continuation_delivery_plan_rule with delivery_channel_cases::check_continuation_delivery_plan in bot_setup::continuation_delivery_requires_the_exact_confirmed_receipt
}

pub fn check_continuation_receipt_fields() {
    let (delivery, outcome) = continuation_receipt_fields();
    assert(delivery@ == "delivery"@ && outcome@ == "outcome"@); // checks continuation_receipt_fields_rule with delivery_channel_cases::check_continuation_receipt_fields in bot_setup::continuation_delivery_requires_the_exact_confirmed_receipt
}

pub fn check_continuation_confirmed_receipt(tag: Option<&str>, original: u32) {
    let actual = continuation_confirmed_receipt(tag, original);
    let confirmed = continuation_confirmed_receipt(Some("confirmed"), 23u32);
    let missing = continuation_confirmed_receipt(None, 23u32);
    let unknown = continuation_confirmed_receipt(Some("Confirmed"), 23u32);
    assert((actual == Some(original)) == (tag matches Some(value) && value@ == "confirmed"@)
        && confirmed == Some(23u32) && missing is None && unknown is None); // checks continuation_confirmed_receipt_rule with delivery_channel_cases::check_continuation_confirmed_receipt in bot_setup::continuation_delivery_requires_the_exact_confirmed_receipt
}

pub fn check_channel_owner_wire(subject: &str) {
    let person = channel_owner_wire(ChannelOwner::Person);
    let organization = channel_owner_wire(ChannelOwner::Organization(subject));
    let sample = channel_owner_wire(ChannelOwner::Organization("org"));
    assert(person.kind@ == "human"@ && person.header is None
        && organization.kind@ == "organization"@
        && (organization.header matches Some((key, value))
            && key@ == "X-CMAEG-Owner"@ && value@ == subject@)
        && (sample.header matches Some((_, value)) && value@ == "org"@)); // checks channel_owner_wire_rule with delivery_channel_cases::check_channel_owner_wire in observed_binding::channel_observation_requires_exact_binding_owner_record_version_and_level
}

pub fn check_owned_channel(readback: ChannelReadback) {
    let observed = owned_channel(ChannelOwner::Person, "record", "subject", "provider", None, readback);
    let identity = ChannelIdentity {
        record_id: "record", owner: "subject", owner_kind: "organization",
        provider: "provider", connection_ref: Some("connection"),
    };
    let accepted = owned_channel(
        ChannelOwner::Organization("subject"), "record", "subject", "provider", Some("connection"),
        ChannelReadback {
            definition: identity, record_id: "record", channel_id: "channel",
            version: 1, relay_count: 0, level: "l2",
        },
    );
    let wrong_kind = owned_channel(
        ChannelOwner::Person, "record", "subject", "provider", Some("connection"),
        ChannelReadback {
            definition: identity, record_id: "record", channel_id: "channel",
            version: 1, relay_count: 0, level: "l2",
        },
    );
    let wrong_subject = owned_channel(
        ChannelOwner::Organization("other"), "record", "other", "provider", Some("connection"),
        ChannelReadback {
            definition: identity, record_id: "record", channel_id: "channel",
            version: 1, relay_count: 0, level: "l2",
        },
    );
    proof {
        reveal_strlit("channel");
        reveal_strlit("l2");
        assert(vstd::string::is_ascii("channel"));
        assert(vstd::string::is_ascii("l2"));
        vstd::string::is_ascii_spec_bytes("channel");
        vstd::string::is_ascii_spec_bytes("l2");
    }
    assert((observed ==> readback.definition.owner@ == "subject"@
        && readback.definition.owner_kind@ == "human"@
        && readback.record_id@ == "record"@ && readback.relay_count == 1)
        && accepted && !wrong_kind && !wrong_subject); // checks owned_channel_rule with delivery_channel_cases::check_owned_channel in observed_binding::channel_observation_requires_exact_binding_owner_record_version_and_level
}

pub fn check_observed_channel_route(route: u32) {
    let connection = observed_channel_route(Some("connection"), "issuer", None::<ChannelRelay<u32>>);
    let missing = observed_channel_route(None, "issuer", None::<ChannelRelay<u32>>);
    let relay = observed_channel_route(None, "issuer", Some(ChannelRelay {
        kind: "nyxid_relay", issuer: "issuer", platform: "telegram-new", route,
    }));
    let foreign = observed_channel_route(None, "issuer", Some(ChannelRelay {
        kind: "nyxid_relay", issuer: "other", platform: "telegram-new", route: 5u32,
    }));
    assert(connection is Connection && missing is Refused && foreign is Refused
        && (relay matches ChannelRoute::Relay(original) && original == route)); // checks observed_channel_route_rule with delivery_channel_cases::check_observed_channel_route in observed_binding::channel_observation_requires_exact_binding_owner_record_version_and_level
}

pub fn check_channel_endpoint_pair(callback: &str, event: &str) {
    let actual = channel_endpoint_pair(Some("callback"), Some("event"), callback, event);
    let accepted = channel_endpoint_pair(Some("callback"), Some("event"), "callback", "event");
    let foreign = channel_endpoint_pair(Some("callback"), Some("event"), "callback", "elsewhere");
    let absent = channel_endpoint_pair(Some("callback"), None, "callback", "event");
    assert(actual == (callback@ == "callback"@ && event@ == "event"@)
        && accepted && !foreign && !absent); // checks channel_endpoint_pair_rule with delivery_channel_cases::check_channel_endpoint_pair in observed_binding::channel_observation_requires_exact_binding_owner_record_version_and_level
}

}

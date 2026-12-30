//! Bind channel reads and writes to their retained owner and route.

use super::{
    channel_binding_matches, level, provider_readback::matches_relay_source, ChannelIdentity,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("channel_authority_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ChannelOwner<'a> {
    Person,
    Organization(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ChannelOwnerWire<'a> {
    pub kind: &'static str,
    pub header: Option<(&'static str, &'a str)>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_owner_wire_rule(owner, result)))]
pub fn channel_owner_wire(owner: ChannelOwner<'_>) -> ChannelOwnerWire<'_> {
    match owner {
        ChannelOwner::Person => ChannelOwnerWire {
            kind: "human",
            header: None,
        },
        ChannelOwner::Organization(subject) => ChannelOwnerWire {
            kind: "organization",
            header: Some(("X-CMAEG-Owner", subject)),
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ChannelReadback<'a> {
    pub definition: ChannelIdentity<'a>,
    pub record_id: &'a str,
    pub channel_id: &'a str,
    pub version: u64,
    pub relay_count: usize,
    pub level: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owned_channel_rule(owner, record, subject, provider, connection, observed, result)))]
pub fn owned_channel(
    owner: ChannelOwner<'_>,
    record: &str,
    subject: &str,
    provider: &str,
    connection: Option<&str>,
    observed: ChannelReadback<'_>,
) -> bool {
    channel_binding_matches(
        ChannelIdentity {
            record_id: record,
            owner: subject,
            owner_kind: channel_owner_wire(owner).kind,
            provider,
            connection_ref: connection,
        },
        observed.definition,
        observed.record_id,
        observed.channel_id.as_bytes().len(),
        observed.version,
        observed.relay_count,
        level(observed.level),
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ChannelRelay<'a, T> {
    pub kind: &'a str,
    pub issuer: &'a str,
    pub platform: &'a str,
    pub route: T,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ChannelRoute<T> {
    Connection,
    Relay(T),
    Refused,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observed_channel_route_rule(connection, issuer, relay, result)))]
pub fn observed_channel_route<T>(
    connection: Option<&str>,
    issuer: &str,
    relay: Option<ChannelRelay<'_, T>>,
) -> ChannelRoute<T> {
    if connection.is_some() {
        return ChannelRoute::Connection;
    }
    match relay {
        Some(relay) if matches_relay_source(relay.kind, relay.issuer, issuer, relay.platform) => {
            ChannelRoute::Relay(relay.route)
        }
        _ => ChannelRoute::Refused,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_endpoint_pair_rule(expected_callback, expected_event, callback, event, result)))]
pub fn channel_endpoint_pair(
    expected_callback: Option<&str>,
    expected_event: Option<&str>,
    callback: &str,
    event: &str,
) -> bool {
    match (expected_callback, expected_event) {
        (Some(expected_callback), Some(expected_event)) => {
            callback == expected_callback && event == expected_event
        }
        _ => false,
    }
}

use cma_runtime::desktop_transport_plan::*;

use vstd::prelude::*;

verus! {

pub fn check_open_flags() {
    let flags = listener_open_flags(0x20, 0x10, 0x40);
    let overlap = listener_open_flags(0x20, 0x20, 0x40);
    assert((0x20i32 | 0x10i32 | 0x40i32) == 0x70i32) by (bit_vector);
    assert((0x20i32 | 0x20i32 | 0x40i32) == 0x60i32) by (bit_vector);
    assert(flags == 0x70 && overlap == 0x60); // checks listener_open_flags_rule as transport-open-flags with desktop_transport_plan_client::check_open_flags in desktop_transport_plan::listener_open_flags_contract
}

pub fn check_descriptor() {
    let negative = listener_descriptor(-2);
    let zero = listener_descriptor(0);
    let opened = listener_descriptor(73);
    assert(negative.is_none() && zero == Some(0i32) && opened == Some(73i32)); // checks listener_descriptor_rule as transport-descriptor with desktop_transport_plan_client::check_descriptor in desktop_transport_plan::listener_descriptor_contract
}

pub fn check_socket_mode() {
    let socket = listener_socket_mode(0o140600, 0o170000, 0o140000);
    let link = listener_socket_mode(0o120777, 0o170000, 0o140000);
    assert((0o140600u32 & 0o170000u32) == 0o140000u32) by (bit_vector);
    assert((0o120777u32 & 0o170000u32) != 0o140000u32) by (bit_vector);
    assert(socket && !link); // checks listener_socket_mode_rule as transport-socket-mode with desktop_transport_plan_client::check_socket_mode in desktop_transport_plan::listener_socket_mode_contract
}

pub fn check_peer() {
    let peer = listener_peer_observed(7, Some(93));
    let disappeared = listener_peer_observed(7, None);
    assert(peer == Some((7i32, 93u64)) && disappeared.is_none()); // checks listener_peer_observed_rule as transport-peer with desktop_transport_plan_client::check_peer in desktop_transport_plan::listener_peer_observed_contract
}

pub fn check_token_flags() {
    let flags = token_map_flags(1, 2);
    let overlap = token_map_flags(1, 1);
    assert((1u32 | 2u32) == 3u32) by (bit_vector);
    assert((1u32 | 1u32) == 1u32) by (bit_vector);
    assert(flags == 3 && overlap == 1); // checks token_map_flags_rule as transport-token-flags with desktop_transport_plan_client::check_token_flags in desktop_transport_plan::token_map_flags_contract
}

pub fn check_token_record() {
    let record = token_map_record("fixture", "/proc/7/fd/9");
    let empty = token_map_record("", "");
    assert(record.token@ == "fixture"@ && record.separator@ == ": unix_socket:"@ && record.destination@ == "/proc/7/fd/9"@ && record.end@ == "\n"@ && empty.token@ == ""@ && empty.destination@ == ""@); // checks token_map_record_rule as transport-token-record with desktop_transport_plan_client::check_token_record in desktop_transport_plan::token_map_record_contract
}

pub fn check_token_effects() {
    let plan = token_map_effects(1, 2, 4, 8);
    assert((1i32 | 2i32 | 4i32 | 8i32) == 15i32) by (bit_vector);
    assert(plan@[0] == TokenMapEffect::Resize(0) && plan@[1] == TokenMapEffect::WriteAt(0) && plan@[2] == TokenMapEffect::Seal(15)); // checks token_map_effects_rule as transport-token-effects with desktop_transport_plan_client::check_token_effects in desktop_transport_plan::token_map_effects_contract
}

pub fn check_endpoint() {
    let endpoint = descriptor_endpoint(7, 9);
    assert(endpoint.prefix@ == "/proc/"@ && endpoint.process == 7 && endpoint.separator@ == "/fd/"@ && endpoint.descriptor == 9); // checks descriptor_endpoint_rule as transport-endpoint with desktop_transport_plan_client::check_endpoint in desktop_transport_plan::descriptor_endpoint_contract
}

pub fn check_destination() {
    let guarded = display_destination(Some(7u64), 9u64);
    let configured = display_destination(None::<u64>, 9u64);
    assert((guarded matches DisplayDestination::Guarded { binding, url } && binding == 7 && url@ == "ws://127.0.0.1:6080/websockify"@) && configured == DisplayDestination::Configured(9u64)); // checks display_destination_rule as transport-destination with desktop_transport_plan_client::check_destination in desktop_transport_plan::display_destination_contract
}

pub fn check_handshake() {
    let handshake = display_handshake(7u64, 9u64);
    assert(handshake.url == 7 && handshake.credential == 9 && handshake.header@ == "host"@ && handshake.sensitive && handshake.message_limit == 8388608 && handshake.frame_limit == 8388608); // checks display_handshake_rule as transport-handshake with desktop_transport_plan_client::check_handshake in desktop_transport_plan::display_handshake_contract
}

pub fn check_upgrade() {
    let connected = display_upgrade::<u64, u64, u64>(Ok((7, 9)));
    let refused = display_upgrade::<u64, u64, u64>(Err(5));
    assert(connected == Ok(7u64) && refused == Err(())); // checks display_upgrade_rule as transport-upgrade with desktop_transport_plan_client::check_upgrade in desktop_transport_plan::display_upgrade_contract
}

pub fn check_deadline() {
    let connected = display_within_deadline::<u64, u64, u64>(Ok(Ok(7)), 9);
    let refused = display_within_deadline::<u64, u64, u64>(Ok(Err(5)), 9);
    let timed_out = display_within_deadline::<u64, u64, u64>(Err(1), 9);
    assert(connected == Ok(7u64) && refused == Err(5u64) && timed_out == Err(9u64)); // checks display_within_deadline_rule as transport-deadline with desktop_transport_plan_client::check_deadline in desktop_transport_plan::display_within_deadline_contract
}

pub fn check_backend() {
    let existing = listener_backend(Some(7u64));
    let missing = listener_backend(None::<u64>);
    assert(existing == ListenerBackend::Reuse(7u64) && (missing matches ListenerBackend::Discover(name) && name@ == "rfb.sock"@)); // checks listener_backend_rule as transport-backend with desktop_transport_plan_client::check_backend in desktop_transport_plan::listener_backend_contract
}

pub fn check_publication() {
    let plan = listener_publication(7u64);
    assert(plan.directory == 7 && plan.ready_marker@ == "token-ready"@ && plan.proxy_socket@ == "display.sock"@); // checks listener_publication_rule as transport-publication with desktop_transport_plan_client::check_publication in desktop_transport_plan::listener_publication_contract
}

pub fn check_ready_marker() {
    let existing = listener_ready_marker(true, 7u64);
    let missing = listener_ready_marker(false, 9u64);
    assert(existing.is_none() && missing == Some(9u64)); // checks listener_ready_marker_rule as transport-ready-marker with desktop_transport_plan_client::check_ready_marker in desktop_transport_plan::listener_ready_marker_contract
}

}

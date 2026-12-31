use cma_runtime::desktop_transport_plan::*;

#[test]
fn listener_open_flags_contract() {
    let flags = listener_open_flags(0x20, 0x10, 0x40);
    let overlap = listener_open_flags(0x20, 0x20, 0x40);
    assert!(flags == 0x70 && overlap == 0x60);
}

#[test]
fn listener_descriptor_contract() {
    let negative = listener_descriptor(-2);
    let zero = listener_descriptor(0);
    let opened = listener_descriptor(73);
    assert!(negative.is_none() && zero == Some(0i32) && opened == Some(73i32));
}

#[test]
fn listener_socket_mode_contract() {
    let socket = listener_socket_mode(0o140600, 0o170000, 0o140000);
    let link = listener_socket_mode(0o120777, 0o170000, 0o140000);
    assert!(socket && !link);
}

#[test]
fn listener_peer_observed_contract() {
    let peer = listener_peer_observed(7, Some(93));
    let disappeared = listener_peer_observed(7, None);
    assert!(peer == Some((7i32, 93u64)) && disappeared.is_none());
}

#[test]
fn token_map_flags_contract() {
    let flags = token_map_flags(1, 2);
    let overlap = token_map_flags(1, 1);
    assert!(flags == 3 && overlap == 1);
}

#[test]
fn token_map_record_contract() {
    let record = token_map_record("fixture", "/proc/7/fd/9");
    let empty = token_map_record("", "");
    assert!(
        format!(
            "{}{}{}{}",
            record.token, record.separator, record.destination, record.end
        ) == "fixture: unix_socket:/proc/7/fd/9\n"
            && empty.token.is_empty()
            && empty.destination.is_empty()
    );
}

#[test]
fn token_map_effects_contract() {
    let plan = token_map_effects(1, 2, 4, 8);
    assert!(
        plan == [
            TokenMapEffect::Resize(0),
            TokenMapEffect::WriteAt(0),
            TokenMapEffect::Seal(15)
        ]
    );
}

#[test]
fn descriptor_endpoint_contract() {
    let endpoint = descriptor_endpoint(7, 9);
    assert!(
        format!(
            "{}{}{}{}",
            endpoint.prefix, endpoint.process, endpoint.separator, endpoint.descriptor
        ) == "/proc/7/fd/9"
    );
}

#[test]
fn display_destination_contract() {
    let guarded = display_destination(Some(7u64), 9u64);
    let configured = display_destination(None::<u64>, 9u64);
    assert!(
        guarded
            == DisplayDestination::Guarded {
                binding: 7,
                url: "ws://127.0.0.1:6080/websockify"
            }
            && configured == DisplayDestination::Configured(9u64)
    );
}

#[test]
fn display_handshake_contract() {
    let handshake = display_handshake(7u64, 9u64);
    assert!(
        handshake
            == DisplayHandshake {
                url: 7,
                credential: 9,
                header: "host",
                sensitive: true,
                message_limit: 8388608,
                frame_limit: 8388608
            }
    );
}

#[test]
fn display_upgrade_contract() {
    let connected = display_upgrade::<u64, u64, u64>(Ok((7, 9)));
    let refused = display_upgrade::<u64, u64, u64>(Err(5));
    assert!(connected == Ok(7u64) && refused == Err(()));
}

#[test]
fn display_within_deadline_contract() {
    let connected = display_within_deadline::<u64, u64, u64>(Ok(Ok(7)), 9);
    let refused = display_within_deadline::<u64, u64, u64>(Ok(Err(5)), 9);
    let timed_out = display_within_deadline::<u64, u64, u64>(Err(1), 9);
    assert!(connected == Ok(7u64) && refused == Err(5u64) && timed_out == Err(9u64));
}

#[test]
fn listener_backend_contract() {
    let existing = listener_backend(Some(7u64));
    let missing = listener_backend(None::<u64>);
    assert!(
        existing == ListenerBackend::Reuse(7u64)
            && missing == ListenerBackend::Discover("rfb.sock")
    );
}

#[test]
fn listener_publication_contract() {
    let plan = listener_publication(7u64);
    assert!(
        plan == ListenerPublication {
            directory: 7,
            ready_marker: "token-ready",
            proxy_socket: "display.sock"
        }
    );
}

#[test]
fn listener_ready_marker_contract() {
    let existing = listener_ready_marker(true, 7u64);
    let missing = listener_ready_marker(false, 9u64);
    assert!(existing.is_none() && missing == Some(9u64));
}

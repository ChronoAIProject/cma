use cma_sandbox_adapter::template_network_admission::*;

#[test]
fn network_byte_and_list_limits_preserve_the_original_boundary() {
    assert_eq!(network_bytes(65535, 1), Some(65536));
    assert_eq!(network_bytes(65536, 1), None);
    assert_eq!(network_bytes(usize::MAX, 1), None);
    assert_eq!(network_writer_bytes(65535, 1, 65536), (65536, true));
    assert_eq!(network_writer_bytes(65536, 1, 65536), (65537, false));
    assert_eq!(
        network_writer_bytes(usize::MAX, 1, 65536),
        (usize::MAX, false)
    );
    assert!(network_count(64));
    assert!(!network_count(65));
}

#[test]
fn network_entries_visit_every_original_value_in_order() {
    use std::cell::RefCell;

    let seen = RefCell::new(Vec::new());
    let check = |value: &u8| {
        seen.borrow_mut().push(*value);
        *value != 0
    };
    assert!(network_entries_valid(network_optional_list(None), check));
    assert!(seen.borrow().is_empty());
    let original = [1, 2, 0, 3];
    let list = network_optional_list(Some(original.as_slice()));
    assert!(std::ptr::eq(list, original.as_slice()));
    assert!(!network_entries_valid(list, check));
    assert_eq!(seen.into_inner(), [1, 2, 0]);
}

#[test]
fn network_ports_do_not_admit_names_or_invalid_ranges() {
    for (protocol, port, end, expected) in [
        (None, NetworkPort::Number(1), None, true),
        (Some("SCTP"), NetworkPort::Number(65535), Some(65535), true),
        (Some("UDP"), NetworkPort::Any, None, true),
        (None, NetworkPort::Number(65536), None, false),
        (None, NetworkPort::Named("named"), None, false),
        (Some("TCP"), NetworkPort::Number(80), Some(79), false),
        (None, NetworkPort::Any, Some(80), false),
        (Some("tcp"), NetworkPort::Number(80), None, false),
    ] {
        assert_eq!(network_port(protocol, port, end), expected);
    }
}

#[test]
fn network_blocks_require_canonical_addresses_and_proper_subnets() {
    assert_eq!(network_parsed_address::<u64, _>(Err("invalid address")), None);
    assert_eq!(network_parsed_address::<_, &str>(Ok(151u64)), Some(151));
    let parent = NetworkRange {
        ipv6: false,
        address: 0,
        first: 0,
        last: 255,
    };
    let child = NetworkRange {
        last: 127,
        ..parent
    };
    assert!(network_peer_selectors_allowed(false, false));
    for (namespace, pod) in [(true, false), (false, true), (true, true)] {
        assert!(!network_peer_selectors_allowed(namespace, pod));
    }
    assert!(network_block("0.0.0.0/24", "0.0.0.0/24", parent));
    assert!(!network_block(
        "0.0.0.1/24",
        "0.0.0.1/24",
        NetworkRange {
            address: 1,
            ..parent
        }
    ));
    assert!(!network_block("2001:DB8::/32", "2001:db8::/32", parent));
    assert!(network_exclusion(parent, child));
    assert!(!network_exclusion(parent, parent));
    assert!(!network_exclusion(
        parent,
        NetworkRange {
            ipv6: true,
            ..child
        }
    ));
    assert!(!network_exclusion(
        parent,
        NetworkRange {
            first: 256,
            last: 511,
            ..child
        }
    ));
}

use cma_sandbox_contract::native_network::*;

#[test]
fn template_bytes_include_the_last_write() {
    assert_eq!(native_network_bytes(65_535, 1), (65_536, true));
    assert_eq!(native_network_bytes(65_535, 2), (65_537, false));
    assert_eq!(native_network_bytes(usize::MAX, 1), (usize::MAX, false));
}

#[test]
fn template_network_refuses_foreign_ranges_and_invalid_ports() {
    use NativeNetworkCheck::*;
    let outer = NativeNetworkRange {
        raw: "outer",
        rendered: "outer",
        family_bits: 32,
        address: 8,
        first: 8,
        last: 15,
    };
    let inner = NativeNetworkRange {
        raw: "inner",
        rendered: "inner",
        family_bits: 32,
        address: 8,
        first: 8,
        last: 11,
    };
    assert!(native_network_check(Exclusion(outer, inner)));
    for excluded in [
        outer,
        NativeNetworkRange {
            family_bits: 128,
            ..inner
        },
        NativeNetworkRange {
            address: 16,
            first: 16,
            last: 19,
            ..inner
        },
    ] {
        assert!(!native_network_check(Exclusion(outer, excluded)));
    }
    assert!(!native_network_check(Block(
        NativeNetworkRange {
            address: 9,
            ..outer
        },
        None
    )));
    assert!(native_network_check(RuleWidths(Some(64), Some(64))));
    assert!(!native_network_check(RuleWidths(None, Some(65))));
    assert!(!native_network_check(PeerSelectors(true, false)));
    assert!(native_network_check(Port {
        protocol: Some("SCTP"),
        start: NativePort::Number(1),
        end: Some(65535)
    }));
    for (protocol, start, end) in [
        (Some("HTTP"), NativePort::Missing, None),
        (None, NativePort::Missing, Some(1)),
        (None, NativePort::Named("port"), None),
        (None, NativePort::Number(2), Some(1)),
        (None, NativePort::Number(1), Some(65536)),
        (None, NativePort::Number(0), None),
    ] {
        assert!(!native_network_check(Port {
            protocol,
            start,
            end
        }));
    }
}

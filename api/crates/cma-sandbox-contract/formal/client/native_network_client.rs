use cma_sandbox_contract::native_network::*;
use vstd::prelude::*;

verus! {

pub fn check_native_network_bytes() {
    let exact = native_network_bytes(65_535, 1);
    let over = native_network_bytes(65_535, 2);
    let saturated = native_network_bytes(usize::MAX, 1);
    assert(exact == (65_536usize, true) && over == (65_537usize, false) && saturated == (usize::MAX, false)); // checks native_network_bytes_result with native_network_client::check_native_network_bytes in boundary::native_network::template_bytes_include_the_last_write
}

pub fn check_native_network_policy() {
    proof { reveal_strlit("TCP"); reveal_strlit("HTTP"); }
    let outer = NativeNetworkRange { raw: "outer", rendered: "outer", family_bits: 32, address: 8, first: 8, last: 15 };
    let inner = NativeNetworkRange { raw: "inner", rendered: "inner", family_bits: 32, address: 8, first: 8, last: 11 };
    let limits = native_network_check(NativeNetworkCheck::RuleWidths(Some(64), None));
    let over = native_network_check(NativeNetworkCheck::RuleWidths(None, Some(65)));
    let selectors = native_network_check(NativeNetworkCheck::PeerSelectors(true, false));
    let noncanonical = native_network_check(NativeNetworkCheck::Block(NativeNetworkRange { address: 9, ..outer }, None));
    let exclude = native_network_check(NativeNetworkCheck::Exclusion(outer, inner));
    let equal = native_network_check(NativeNetworkCheck::Exclusion(outer, outer));
    let port = native_network_check(NativeNetworkCheck::Port { protocol: Some("TCP"), start: NativePort::Number(1), end: Some(65535) });
    let unnumbered = native_network_check(NativeNetworkCheck::Port { protocol: None, start: NativePort::Missing, end: Some(1) });
    let protocol = native_network_check(NativeNetworkCheck::Port { protocol: Some("HTTP"), start: NativePort::Missing, end: None });
    assert(limits && !over && !selectors && !noncanonical && exclude && !equal && port && !unnumbered && !protocol); // checks native_network_check_result with native_network_client::check_native_network_policy in boundary::native_network::template_network_refuses_foreign_ranges_and_invalid_ports
}

}

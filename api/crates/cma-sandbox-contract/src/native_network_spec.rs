verus! {

pub open spec fn native_network_bytes_result(used: usize, added: usize, result: (usize, bool)) -> bool {
    let total = used as int + added as int;
    let saturated = if total <= usize::MAX { total } else { usize::MAX as int };
    result.0 == saturated && (result.1 <==> total <= 65_536)
}

pub open spec fn acceptable_template_port(protocol: Option<&str>, start: NativePort<'_>, end: Option<i32>) -> bool {
    &&& (protocol is None || (protocol matches Some(protocol) && (protocol@ == "TCP"@ || protocol@ == "UDP"@ || protocol@ == "SCTP"@)))
    &&& (start is Missing && end is None || (start matches NativePort::Number(first) && 1 <= first <= 65535 &&
        (end is None || (end matches Some(last) && first <= last <= 65535))))
}

pub open spec fn native_network_check_result(check: NativeNetworkCheck<'_>, valid: bool) -> bool {
    valid <==> match check {
        NativeNetworkCheck::RuleWidths(left, right) => (left is None || (left matches Some(n) && n <= 64))
            && (right is None || (right matches Some(n) && n <= 64)),
        NativeNetworkCheck::PeerSelectors(namespace, pod) => !namespace && !pod,
        NativeNetworkCheck::Block(block, excluded) => block.raw@ == block.rendered@
            && block.address == block.first && (excluded is None || (excluded matches Some(n) && n <= 64)),
        NativeNetworkCheck::Exclusion(outer, inner) => (inner.raw@ == inner.rendered@ && inner.address == inner.first)
            && outer.family_bits == inner.family_bits && outer.first <= inner.first && inner.last <= outer.last
            && (outer.first < inner.first || inner.last < outer.last),
        NativeNetworkCheck::Port { protocol, start, end } => acceptable_template_port(protocol, start, end),
    }
}

}

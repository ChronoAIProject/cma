verus! {

pub open spec fn same_proxy_identity(a: &ProxyNetwork, b: &ProxyNetwork) -> bool {
    (a.ipv6, a.address, a.prefix) == (b.ipv6, b.address, b.prefix)
}

pub open spec fn uses_pinned_proxy_networks(actual: Seq<ProxyNetwork>, pinned: Seq<ProxyNetwork>) -> bool {
    actual.len() == 0 || (actual.len() == pinned.len()
        && forall|i: int| 0 <= i < actual.len() ==> same_proxy_identity(&(#[trigger] actual[i]), &pinned[i]))
}

pub open spec fn proxy_networks_overlap(a: &ProxyNetwork, b: &ProxyNetwork) -> bool {
    a.ipv6 == b.ipv6 && a.first <= b.last && b.first <= a.last
}

pub open spec fn any_proxy_overlap(gfe: Seq<ProxyNetwork>, cloudflare: Seq<ProxyNetwork>) -> bool {
    exists|i: int, j: int| #![trigger gfe[i], cloudflare[j]]
        0 <= i < gfe.len() && 0 <= j < cloudflare.len()
        && proxy_networks_overlap(&gfe[i], &cloudflare[j])
}

pub open spec fn cloudflare_network_rule(
    gfe: Seq<ProxyNetwork>, actual: Seq<ProxyNetwork>, pinned: Seq<ProxyNetwork>, refusal: Option<CloudflareRefusal>,
) -> bool {
    let exact = uses_pinned_proxy_networks(actual, pinned);
    match refusal {
        None => exact && !any_proxy_overlap(gfe, actual),
        Some(CloudflareRefusal::PinnedSet) => !exact,
        Some(CloudflareRefusal::Overlap) => exact && any_proxy_overlap(gfe, actual),
    }
}
}

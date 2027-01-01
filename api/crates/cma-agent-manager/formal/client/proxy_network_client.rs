use cma_agent_manager::{cloudflare_network_refusal, CloudflareRefusal, ProxyNetwork};
use vstd::prelude::*;

verus! {

pub fn check_cloudflare(gfe: &[ProxyNetwork], actual: &[ProxyNetwork], pinned: &[ProxyNetwork]) {
    let refusal = cloudflare_network_refusal(gfe, actual, pinned);
    let ghost borrowed = actual.len() != 0 && (actual.len() != pinned.len()
        || exists|i: int| 0 <= i < actual.len() && i < pinned.len()
            && ((#[trigger] actual@[i]).address != pinned@[i].address
                || actual@[i].prefix != pinned@[i].prefix
                || actual@[i].ipv6 != pinned@[i].ipv6));
    let ghost overlap = exists|i: int, j: int| #![trigger gfe@[i], actual@[j]]
        0 <= i < gfe.len() && 0 <= j < actual.len() && gfe@[i].ipv6 == actual@[j].ipv6
        && gfe@[i].first <= actual@[j].last && actual@[j].first <= gfe@[i].last;
    let ghost claim = match refusal {
        None => !borrowed && !overlap,
        Some(CloudflareRefusal::PinnedSet) => borrowed,
        Some(CloudflareRefusal::Overlap) => !borrowed && overlap,
    };
    assert(claim); // checks cloudflare_network_rule as cloudflare_network_rule with proxy_network_client::check_cloudflare in scalar_boundary::network_and_environment_lookup_preserve_boundaries

    let only = [ProxyNetwork {ipv6: false, address: 16, prefix: 28, first: 16, last: 31}];
    let nested = [ProxyNetwork {ipv6: false, address: 19, prefix: 32, first: 19, last: 19}];
    let other_family = [ProxyNetwork {ipv6: true, address: 19, prefix: 128, first: 19, last: 19}];
    let conflict = cloudflare_network_refusal(&nested, &only, &only);
    let rejected_first = cloudflare_network_refusal(&nested, &only, &[]);
    let separate = cloudflare_network_refusal(&other_family, &only, &only);
    let disabled = cloudflare_network_refusal(&nested, &[], &only);
    assert(conflict is Some && conflict->0 is Overlap);
    assert(rejected_first is Some && rejected_first->0 is PinnedSet);
    assert(separate is None && disabled is None);
}
}

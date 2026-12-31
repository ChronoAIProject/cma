//! Precedence and range checks for trusted proxy networks.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("proxy_network_decision_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProxyNetwork {
    pub ipv6: bool,
    pub address: u128,
    pub prefix: u8,
    pub first: u128,
    pub last: u128,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CloudflareRefusal {
    PinnedSet,
    Overlap,
}

// Rule — Cloudflare must be disabled or use the exact pinned sequence, with no trusted proxy overlap.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal =>
    ensures cloudflare_network_rule(gfe@, cloudflare@, pinned@, refusal),
))]
pub fn cloudflare_network_refusal(
    gfe: &[ProxyNetwork],
    cloudflare: &[ProxyNetwork],
    pinned: &[ProxyNetwork],
) -> Option<CloudflareRefusal> {
    if cloudflare.is_empty() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(!any_proxy_overlap(gfe@, cloudflare@)); }
        return None;
    }
    if cloudflare.len() != pinned.len() {
        return Some(CloudflareRefusal::PinnedSet);
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= cloudflare.len() == pinned.len(), cloudflare.len() > 0,
            forall|i: int| 0 <= i < index ==> same_proxy_identity(&(#[trigger] cloudflare@[i]), &pinned@[i]),
        decreases cloudflare.len() - index,
    ))]
    while index < cloudflare.len() {
        let actual = &cloudflare[index];
        let expected = &pinned[index];
        if actual.ipv6 != expected.ipv6 || actual.address != expected.address || actual.prefix != expected.prefix {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!same_proxy_identity(&cloudflare@[index as int], &pinned@[index as int]));
                assert(!uses_pinned_proxy_networks(cloudflare@, pinned@));
            }
            return Some(CloudflareRefusal::PinnedSet);
        }
        index += 1;
    }
    let mut left = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant left <= gfe.len(), uses_pinned_proxy_networks(cloudflare@, pinned@),
            forall|i: int, j: int| #![trigger gfe@[i], cloudflare@[j]]
                0 <= i < left && 0 <= j < cloudflare.len() ==>
                !proxy_networks_overlap(&gfe@[i], &cloudflare@[j]),
        decreases gfe.len() - left,
    ))]
    while left < gfe.len() {
        let a = &gfe[left];
        let mut right = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant left < gfe.len(), right <= cloudflare.len(),
                uses_pinned_proxy_networks(cloudflare@, pinned@),
                *a == gfe@[left as int],
                forall|j: int| 0 <= j < right ==> !proxy_networks_overlap(a, &(#[trigger] cloudflare@[j])),
            decreases cloudflare.len() - right,
        ))]
        while right < cloudflare.len() {
            let b = &cloudflare[right];
            if a.ipv6 == b.ipv6 && a.first <= b.last && b.first <= a.last {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(exists|i: int, j: int| #![trigger gfe@[i], cloudflare@[j]]
                        0 <= i < gfe.len() && 0 <= j < cloudflare.len()
                            && proxy_networks_overlap(&gfe@[i], &cloudflare@[j])) by {
                        assert(proxy_networks_overlap(&gfe@[left as int], &cloudflare@[right as int]));
                    };
                }
                return Some(CloudflareRefusal::Overlap);
            }
            right += 1;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall|i: int, j: int| #![trigger gfe@[i], cloudflare@[j]]
                0 <= i <= left && 0 <= j < cloudflare.len() implies
                !proxy_networks_overlap(&gfe@[i], &cloudflare@[j]) by {
                if i == left {
                    assert(!proxy_networks_overlap(a, &cloudflare@[j]));
                }
            };
        }
        left += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(!any_proxy_overlap(gfe@, cloudflare@)); }
    None
}

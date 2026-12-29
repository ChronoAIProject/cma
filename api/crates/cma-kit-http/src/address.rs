use reqwest::Url;
use std::net::{IpAddr, Ipv4Addr};

use crate::rules::{self, Address, TargetHost};

// formal: core — Parse the URL, pass its authority to the checked target policy, and preserve the accepted URL. | rules::keep_target
pub fn public_https_target(raw: &str) -> Option<Url> {
    let url = Url::parse(raw).ok()?;
    let host = url.host().map(|host| match host {
        url::Host::Domain(_) => TargetHost::Domain,
        url::Host::Ipv4(ip) => TargetHost::Literal(Address::V4(ip.to_bits())),
        url::Host::Ipv6(ip) => TargetHost::Literal(Address::V6(ip.to_bits())),
    });
    rules::keep_target(
        url.scheme() == "https",
        host,
        !url.username().is_empty(),
        url.password().is_some(),
        url.fragment().is_some(),
    )
    .then_some(url)
}

// formal: core — Convert the address to its network-order integer and apply the checked family policy. | rules::public_address
pub fn public_ip(ip: IpAddr) -> bool {
    rules::public_address(ip.into())
}

impl From<IpAddr> for Address {
    // formal: no decision — Carry the original address family and exact network-order bits.
    fn from(ip: IpAddr) -> Self {
        match ip {
            IpAddr::V4(ip) => Self::V4(ip.to_bits()),
            IpAddr::V6(ip) => Self::V6(ip.to_bits()),
        }
    }
}

impl From<Address> for IpAddr {
    // formal: no decision — Carry the original address family and exact network-order bits.
    fn from(address: Address) -> Self {
        match address {
            Address::V4(address) => Ipv4Addr::from_bits(address).into(),
            Address::V6(address) => std::net::Ipv6Addr::from_bits(address).into(),
        }
    }
}

/// Canonicalize IPv4-mapped addresses. Native IPv6 stays in its own family.
// formal: core — Project the checked mapped IPv4 word as an address and preserve all unmapped inputs. | rules::mapped_address
pub(crate) fn ipv4_mapped(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => rules::mapped_address(v6.to_bits())
            .map_or(ip, |address| IpAddr::V4(Ipv4Addr::from_bits(address))),
        IpAddr::V4(_) => ip,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn public(raw: &str) -> bool {
        public_ip(raw.parse().unwrap())
    }

    #[test]
    fn refuses_private_loopback_and_local_ranges() {
        for raw in [
            "10.0.0.1",
            "172.16.0.1",
            "192.168.1.1",
            "127.0.0.1",
            "169.254.169.254",
            "0.0.0.0",
            "224.0.0.1",
            "240.0.0.1",
            "::1",
            "::",
            "fe80::1",
            "fc00::1",
        ] {
            assert!(!public(raw), "{raw}");
        }
    }

    #[test]
    fn refuses_carrier_grade_nat_but_not_its_neighbours() {
        assert!(!public("100.64.0.1"));
        assert!(!public("100.127.255.255"));
        assert!(public("100.63.255.255"));
        assert!(public("100.128.0.1"));
    }

    #[test]
    fn refuses_documentation_and_benchmark_ranges() {
        for raw in [
            "192.0.2.1",
            "198.51.100.1",
            "203.0.113.1",
            "198.18.0.1",
            "2001:db8::1",
        ] {
            assert!(!public(raw), "{raw}");
        }
    }

    #[test]
    fn ipv4_mapped_ipv6_follows_the_mapped_address() {
        assert!(!public("::ffff:10.0.0.1"));
        assert!(!public("::ffff:127.0.0.1"));
        assert!(public("::ffff:8.8.8.8"));
    }

    #[test]
    fn accepts_public_unicast_addresses() {
        for raw in [
            "8.8.8.8",
            "1.1.1.1",
            "2606:4700:4700::1111",
            "2001:4860::8888",
        ] {
            assert!(public(raw), "{raw}");
        }
    }

    #[test]
    fn target_requires_a_plain_https_url_without_a_non_public_literal() {
        assert!(public_https_target("https://receiver.example/events").is_some());
        assert!(public_https_target("https://8.8.8.8/events").is_some());
        for raw in [
            "http://receiver.example/events",
            "https://user:pass@receiver.example/events",
            "https://receiver.example/events#fragment",
            "https://10.0.0.1/events",
            "https://[::1]/events",
            "not a url",
        ] {
            assert!(public_https_target(raw).is_none(), "{raw}");
        }
    }
}

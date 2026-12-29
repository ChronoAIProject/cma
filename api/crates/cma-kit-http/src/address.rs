use reqwest::Url;
use std::net::{IpAddr, Ipv4Addr};
// formal: blocked — Validate a parsed HTTPS target and refuse credentials, fragments and blocked literals. URL parser integration has no verified model. | address_ranges_and_mapped_family
pub fn public_https_target(raw: &str) -> Option<Url> {
    let url = Url::parse(raw).ok()?;
    if !crate::rules::https_target(
        url.scheme() == "https",
        url.host_str().is_some(),
        !url.username().is_empty(),
        url.password().is_some(),
        url.fragment().is_some(),
    ) {
        return None;
    }
    match url.host()? {
        url::Host::Ipv4(ip) if !public_ip(IpAddr::V4(ip)) => None,
        url::Host::Ipv6(ip) if !public_ip(IpAddr::V6(ip)) => None,
        _ => Some(url),
    }
}
// formal: core — Classify native and mapped IP addresses using octets and native IPv6 segments. | rules::public_v4
pub fn public_ip(ip: IpAddr) -> bool {
    match ipv4_mapped(ip) {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            crate::rules::public_v4(a, b, c)
        }
        IpAddr::V6(ip) => {
            let [first, second, ..] = ip.segments();
            crate::rules::public_native_v6(first, second)
        }
    }
}

/// Canonicalize IPv4-mapped addresses. Native IPv6 stays in its own family.
// formal: core — Convert mapped IPv6 to its low four octets and keep the other address families. | rules::is_mapped
pub(crate) fn ipv4_mapped(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(ip) if crate::rules::is_mapped(ip.to_bits()) => {
            IpAddr::V4(Ipv4Addr::from_bits(ip.to_bits() as u32))
        }
        ip => ip,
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

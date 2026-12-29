//! Derive the network budget key from the peer and trusted forwarding headers.

use crate::address::ipv4_mapped as canonical_ip;
use crate::rules;
use axum::{
    extract::{ConnectInfo, Request},
    http::HeaderMap,
};
use ipnet::IpNet;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};

// formal: blocked — Forwarded headers are authoritative only through a trusted peer. The CIDR and header decisions are open. | forwarded_peer_precedence_and_network_prefix
pub fn resolve_client(
    request: &Request,
    trusted_peers: &[IpNet],
    forwarded_hops: usize,
    cloudflare: &[IpNet],
) -> Option<IpAddr> {
    let peer = request.extensions().get::<ConnectInfo<SocketAddr>>()?;
    let peer_ip = canonical_ip(peer.0.ip());
    let peer_trusted = trusted_peers
        .iter()
        .any(|network| network.contains(&peer_ip));
    let forwarded = peer_trusted
        .then(|| forwarded_client(request.headers(), forwarded_hops, cloudflare))
        .flatten();
    let selected =
        rules::select_client_address(peer_ip.into(), peer_trusted, forwarded.map(Into::into));
    Some(normalize_client_ip(selected.into()))
}

// formal: blocked — Select the trusted hop and corroborate the client address. Header parsing and fallback precedence are open. | forwarded_peer_precedence_and_network_prefix
fn forwarded_client(
    headers: &HeaderMap,
    forwarded_hops: usize,
    cloudflare: &[IpNet],
) -> Option<IpAddr> {
    let mut tokens = Vec::new();
    let mut found = false;
    for value in headers.get_all("x-forwarded-for") {
        found = true;
        let raw = value.to_str().ok()?;
        for token in raw.split(',') {
            let token = token.trim();
            if token.is_empty() {
                return None;
            }
            tokens.push(token);
        }
    }
    if !found {
        return None;
    }
    let index = crate::rules::forwarded_index(tokens.len(), forwarded_hops)?;
    let upstream = tokens[index].parse::<IpAddr>().ok().map(canonical_ip)?;

    // A rewritten address is not authority for the visitor budget.
    if !rules::check_adjacent_visitor(
        cloudflare.iter().any(|network| network.contains(&upstream)),
        headers.contains_key("cf-worker"),
        headers.contains_key("cf-connecting-ipv6"),
    ) {
        return Some(upstream);
    }

    let visitor = rules::adjacent_client_index(index)
        .and_then(|index| tokens[index].parse::<IpAddr>().ok())
        .map(canonical_ip);
    let connecting = single_ip_header(headers, "cf-connecting-ip");
    Some(
        rules::cloudflare_client(
            upstream.into(),
            visitor.map(Into::into),
            connecting.map(Into::into),
        )
        .into(),
    )
}

// formal: blocked — Require a single unpadded parseable IP header. Header and parser contracts remain open. | forwarded_peer_precedence_and_network_prefix
fn single_ip_header(headers: &HeaderMap, name: &'static str) -> Option<IpAddr> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?.to_str().ok()?;
    if !rules::single_ip_header(values.next().is_none(), value.len(), value.trim().len()) {
        return None;
    }
    value.parse::<IpAddr>().ok().map(canonical_ip)
}

// formal: core — Keep a canonical IPv4 address or mask native IPv6 to its first 64 bits. | rules::network_prefix
pub fn normalize_client_ip(ip: IpAddr) -> IpAddr {
    match canonical_ip(ip) {
        IpAddr::V4(ip) => IpAddr::V4(ip),
        IpAddr::V6(ip) => {
            let prefix = crate::rules::network_prefix(u128::from(ip));
            IpAddr::V6(Ipv6Addr::from(prefix))
        }
    }
}

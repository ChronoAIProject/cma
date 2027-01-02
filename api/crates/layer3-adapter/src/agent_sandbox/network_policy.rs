//! Operator-owned Template policy. The controller owns selectors and NetworkPolicies.
use cma_sandbox_contract::native_network::{
    native_network_bytes, native_network_check, NativeNetworkCheck, NativeNetworkRange, NativePort,
};
use k8s_openapi::api::networking::v1::{NetworkPolicyEgressRule, NetworkPolicyIngressRule};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::rejected;
use crate::Result;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct NativeTemplateNetworkPolicy {
    ingress: Vec<NetworkPolicyIngressRule>,
    egress: Vec<NetworkPolicyEgressRule>,
}
// Kubernetes rules contain only strings, integer ports and structural selectors.
impl Eq for NativeTemplateNetworkPolicy {}

impl<'de> Deserialize<'de> for NativeTemplateNetworkPolicy {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Rules {
            ingress: Vec<NetworkPolicyIngressRule>,
            egress: Vec<NetworkPolicyEgressRule>,
        }
        let raw = Value::deserialize(deserializer)?;
        let rules: Rules = serde_json::from_value(raw.clone()).map_err(serde::de::Error::custom)?;
        let policy = Self {
            ingress: rules.ingress,
            egress: rules.egress,
        };
        // Generated Kubernetes decoders otherwise silently discard unknown fields.
        if serde_json::to_value(&policy).map_err(serde::de::Error::custom)? != raw {
            return Err(serde::de::Error::custom(
                "unknown or noncanonical network policy fields",
            ));
        }
        policy.validate().map_err(serde::de::Error::custom)?;
        Ok(policy)
    }
}

impl NativeTemplateNetworkPolicy {
    pub fn parse(raw: &str) -> Result<Self> {
        if raw.len() > 64 * 1024 {
            return Err(rejected("native Template network policy exceeds its bound"));
        }
        serde_json::from_str(raw).map_err(|_| rejected("invalid native Template network policy"))
    }

    pub(crate) fn from_rules(
        ingress: Vec<NetworkPolicyIngressRule>,
        egress: Vec<NetworkPolicyEgressRule>,
    ) -> Result<Self> {
        let policy = Self { ingress, egress };
        policy.validate()?;
        Ok(policy)
    }

    /// Borrow the retained ingress rules in their original order.
    // formal: no decision — Return the full typed slice without projection.
    pub fn ingress(&self) -> &[NetworkPolicyIngressRule] {
        &self.ingress
    }

    /// Borrow the retained egress rules in their original order.
    // formal: no decision — Return the full typed slice without projection.
    pub fn egress(&self) -> &[NetworkPolicyEgressRule] {
        &self.egress
    }

    /// Canonical 64-character lowercase hex digest identifying this static isolation profile.
    pub fn isolation_profile_sha256(&self) -> Result<String> {
        self.validate()?;
        crate::provider_request_digest(&("cma-static-netpol-v1", self))
    }

    // formal: no decision — Pass original typed rules in ingress then egress order to cma_sandbox_contract::native_network::native_network_check and retain the first policy refusal.
    pub(crate) fn validate(&self) -> Result<()> {
        struct ByteCounter {
            len: usize,
        }
        impl std::io::Write for ByteCounter {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                let (len, fits) = native_network_bytes(self.len, buf.len());
                self.len = len;
                if !fits {
                    return Err(std::io::Error::other("oversized"));
                }
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let invalid = || rejected("invalid or oversized native Template network policy");
        let mut counter = ByteCounter { len: 0 };
        if !native_network_check(NativeNetworkCheck::RuleWidths(
            Some(self.ingress.len()),
            Some(self.egress.len()),
        )) {
            return Err(invalid());
        }
        serde_json::to_writer(&mut counter, self).map_err(|_| invalid())?;
        for (peers, ports) in self
            .ingress
            .iter()
            .map(|r| (&r.from, &r.ports))
            .chain(self.egress.iter().map(|r| (&r.to, &r.ports)))
        {
            if !native_network_check(NativeNetworkCheck::RuleWidths(
                peers.as_ref().map(Vec::len),
                ports.as_ref().map(Vec::len),
            )) {
                return Err(invalid());
            }
            for peer in peers.iter().flatten() {
                if let Some(block) = &peer.ip_block {
                    if !native_network_check(NativeNetworkCheck::PeerSelectors(
                        peer.namespace_selector.is_some(),
                        peer.pod_selector.is_some(),
                    )) {
                        return Err(invalid());
                    }
                    let network = block.cidr.parse::<ipnet::IpNet>().map_err(|_| invalid())?;
                    let rendered = network.to_string();
                    let original = observed_range(&block.cidr, &rendered, &network);
                    if !native_network_check(NativeNetworkCheck::Block(
                        original,
                        block.except.as_ref().map(Vec::len),
                    )) {
                        return Err(invalid());
                    }
                    for raw in block.except.iter().flatten() {
                        let excluded = raw.parse::<ipnet::IpNet>().map_err(|_| invalid())?;
                        let rendered = excluded.to_string();
                        let excluded = observed_range(raw, &rendered, &excluded);
                        if !native_network_check(NativeNetworkCheck::Exclusion(original, excluded))
                        {
                            return Err(invalid());
                        }
                    }
                }
            }
            for port in ports.iter().flatten() {
                use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;
                let start = match &port.port {
                    Some(IntOrString::Int(value)) => NativePort::Number(*value),
                    Some(IntOrString::String(name)) => NativePort::Named(name),
                    None => NativePort::Missing,
                };
                if !native_network_check(NativeNetworkCheck::Port {
                    protocol: port.protocol.as_deref(),
                    start,
                    end: port.end_port,
                }) {
                    return Err(invalid());
                }
            }
        }
        Ok(())
    }
}

// formal: no decision — Borrow the supplied texts and each original parsed range's address and endpoints for cma_sandbox_contract::native_network::native_network_check.
fn observed_range<'a>(
    raw: &'a str,
    rendered: &'a str,
    network: &ipnet::IpNet,
) -> NativeNetworkRange<'a> {
    match network {
        ipnet::IpNet::V4(network) => NativeNetworkRange {
            raw,
            rendered,
            family_bits: 32,
            address: u128::from(u32::from(network.addr())),
            first: u128::from(u32::from(network.network())),
            last: u128::from(u32::from(network.broadcast())),
        },
        ipnet::IpNet::V6(network) => NativeNetworkRange {
            raw,
            rendered,
            family_bits: 128,
            address: u128::from(network.addr()),
            first: u128::from(network.network()),
            last: u128::from(network.broadcast()),
        },
    }
}

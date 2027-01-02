//! Operator-owned Template policy. The controller owns selectors and NetworkPolicies.
use k8s_openapi::api::networking::v1::{
    NetworkPolicyEgressRule, NetworkPolicyIngressRule, NetworkPolicyPeer, NetworkPolicyPort,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::rejected;
use crate::Result;
use cma_sandbox_adapter::template_network_admission::{
    network_block, network_bytes, network_count, network_entries_valid, network_exclusion,
    network_optional_list, network_parsed_address, network_peer_selectors_allowed, network_port,
    network_writer_bytes, NetworkPort, NetworkRange,
};

// formal: no decision — Borrow ipnet's original host and inclusive address interval.
fn addresses(network: ipnet::IpNet) -> NetworkRange {
    match network {
        ipnet::IpNet::V4(net) => NetworkRange {
            ipv6: false,
            address: net.addr().to_bits().into(),
            first: net.network().to_bits().into(),
            last: net.broadcast().to_bits().into(),
        },
        ipnet::IpNet::V6(net) => NetworkRange {
            ipv6: true,
            address: net.addr().to_bits(),
            first: net.network().to_bits(),
            last: net.broadcast().to_bits(),
        },
    }
}

// formal: no decision — Read the typed Kubernetes peer once and apply the original ipnet observation through cma_sandbox_adapter::template_network_admission.
fn peer_allowed(peer: &NetworkPolicyPeer) -> bool {
    network_entries_valid(peer.ip_block.as_slice(), |block| {
        if !network_peer_selectors_allowed(
            peer.namespace_selector.is_some(),
            peer.pod_selector.is_some(),
        ) {
            return false;
        }
        let Some(network) = network_parsed_address(block.cidr.parse::<ipnet::IpNet>()) else {
            return false;
        };
        let range = addresses(network);
        let exclusions = network_optional_list(block.except.as_deref());
        network_block(&block.cidr, &network.to_string(), range)
            && network_count(exclusions.len())
            && network_entries_valid(exclusions, |raw| {
                let Some(excluded) = network_parsed_address(raw.parse::<ipnet::IpNet>()) else {
                    return false;
                };
                let child = addresses(excluded);
                // ipnet parses the original addresses and supplies inclusive same-family bounds.
                network_block(raw, &excluded.to_string(), child) && network_exclusion(range, child)
            })
    })
}

// formal: no decision — Project the original Kubernetes port tag and forward it to cma_sandbox_adapter::template_network_admission::network_port.
fn port_allowed(port: &NetworkPolicyPort) -> bool {
    use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;

    let observed = match &port.port {
        Some(IntOrString::Int(number)) => NetworkPort::Number(*number),
        Some(IntOrString::String(name)) => NetworkPort::Named(name),
        None => NetworkPort::Any,
    };
    network_port(port.protocol.as_deref(), observed, port.end_port)
}

// formal: no decision — Supply the original rows to cma_sandbox_adapter::template_network_admission::network_entries_valid after their two size checks.
fn rule_allowed(peers: Option<&[NetworkPolicyPeer]>, ports: Option<&[NetworkPolicyPort]>) -> bool {
    let peers = network_optional_list(peers);
    let ports = network_optional_list(ports);
    network_count(peers.len())
        && network_count(ports.len())
        && network_entries_valid(peers, peer_allowed)
        && network_entries_valid(ports, port_allowed)
}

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
    // formal: blocked — Decode the original Kubernetes policy through Serde after the byte bound. | serde_json and k8s-openapi | cma_sandbox_adapter::template_network_admission::network_bytes checks the original input length. | agent_sandbox::network_policy::tests::native_template_policy_byte_and_list_limits
    pub fn parse(raw: &str) -> Result<Self> {
        if network_bytes(0, raw.len()).is_none() {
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

    // formal: no decision — Traverse the original Serde, Kubernetes and ipnet values with cma_sandbox_adapter::template_network_admission rules for byte and list bounds, peers, exclusions and ports.
    pub(crate) fn validate(&self) -> Result<()> {
        struct ByteCounter {
            len: usize,
            limit: usize,
        }
        impl std::io::Write for ByteCounter {
            // formal: no decision — Use cma_sandbox_adapter::template_network_admission::network_writer_bytes for the updated count and the original oversized result.
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                let (total, fits) = network_writer_bytes(self.len, buf.len(), self.limit);
                self.len = total;
                if fits {
                    Ok(buf.len())
                } else {
                    Err(std::io::Error::other("oversized"))
                }
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let invalid = || rejected("invalid or oversized native Template network policy");
        let mut counter = ByteCounter {
            len: 0,
            limit: 64 * 1024,
        };
        if !network_count(self.ingress.len())
            || !network_count(self.egress.len())
            || serde_json::to_writer(&mut counter, self).is_err()
        {
            return Err(invalid());
        }
        if !network_entries_valid(&self.ingress, |rule| {
            rule_allowed(rule.from.as_deref(), rule.ports.as_deref())
        }) || !network_entries_valid(&self.egress, |rule| {
            rule_allowed(rule.to.as_deref(), rule.ports.as_deref())
        }) {
            return Err(invalid());
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "network_policy_tests.rs"]
mod tests;

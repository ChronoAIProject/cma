//! Operator-owned Template policy. The controller owns selectors and NetworkPolicies.
use k8s_openapi::api::networking::v1::{NetworkPolicyEgressRule, NetworkPolicyIngressRule, NetworkPolicyPeer, NetworkPolicyPort};
use serde::Serialize;
#[cfg(not(verus_keep_ghost))]
use serde::Deserialize;
#[cfg(not(verus_keep_ghost))]
use serde_json::Value;

use super::network_policy_rules::*;
use crate::{AdapterError, Result};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct NativeTemplateNetworkPolicy {
    ingress: Vec<NetworkPolicyIngressRule>,
    egress: Vec<NetworkPolicyEgressRule>,
}
// Kubernetes rules contain only strings, integer ports and structural selectors.
impl Eq for NativeTemplateNetworkPolicy {}

#[cfg(not(verus_keep_ghost))]
impl<'de> Deserialize<'de> for NativeTemplateNetworkPolicy {
    // formal: blocked — Decode the original typed Kubernetes rules and refuse its noncanonical raw fields. | Serde and Kubernetes generated value codec | Assert raw and encoded typed equality before exact policy validation. | network_policy::typed_policy_rejects_unknown_and_preserves_raw_order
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
    // formal: blocked — Enforce the original raw byte bound before decoding the actual policy. | Serde JSON | Apply the exact checked byte bound and keep both rejection diagnostics. | network_policy::typed_policy_rejects_unknown_and_preserves_raw_order
    #[cfg(not(verus_keep_ghost))]
    pub fn parse(raw: &str) -> Result<Self> {
        if !network_policy_byte_count(raw.len()) {
            return Err(rejected("native Template network policy exceeds its bound"));
        }
        serde_json::from_str(raw).map_err(|_| rejected("invalid native Template network policy"))
    }

    // formal: core — Validate the original typed ingress and egress sequences before returning the policy. | agent_sandbox::network_policy::NativeTemplateNetworkPolicy::validate
    pub fn from_rules(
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
    // formal: blocked — Compute the original provider digest only after policy validation. | Native Kubernetes Serde and SHA-256 library | Preserve the canonical serialized tuple and its original domain. | network_policy::typed_policy_rejects_unknown_and_preserves_raw_order
    pub fn isolation_profile_sha256(&self) -> Result<String> {
        self.validate()?;
        crate::provider_request_digest(&("cma-static-netpol-v1", self))
    }

    // formal: blocked — Validate both original lists, canonical CIDRs and exact numeric ports. | Kubernetes generated rule records, ipnet and Serde | Keep the original order, canonical encoded bound and typed refusal for each list. | network_policy::typed_policy_rejects_unknown_and_preserves_raw_order
    pub fn validate(&self) -> Result<()> {
        struct ByteCounter {
            len: usize,
        }
        impl std::io::Write for ByteCounter {
            // formal: core — Count the actual additional bytes up to the same fixed limit. | agent_sandbox::network_policy_rules::network_policy_byte_step
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                let (length, allowed) = network_policy_byte_step(self.len, buf.len());
                self.len = length;
                if !allowed {
                    return Err(std::io::Error::other("oversized"));
                }
                Ok(buf.len())
            }
            // formal: no decision — No underlying writer needs flushing.
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let invalid = || rejected("invalid or oversized native Template network policy");
        let mut counter = ByteCounter { len: 0 };
        if !network_policy_list_counts(self.ingress.len(), self.egress.len())
            || serde_json::to_writer(&mut counter, self).is_err()
        {
            return Err(invalid());
        }
        if !network_policy_all(&self.ingress, |row| policy_direction_allowed(row.from.as_deref(), row.ports.as_deref())) {
            return Err(invalid());
        }
        if !network_policy_all(&self.egress, |row| policy_direction_allowed(row.to.as_deref(), row.ports.as_deref())) {
            return Err(invalid());
        }
        Ok(())
    }
}

// formal: no decision — Preserve the original Wire rejected variant and detail.
fn rejected(detail: &str) -> AdapterError {
    AdapterError::Rejected(detail.into())
}

// formal: core — Check the exact original optional peer and port lists in their order. | agent_sandbox::network_policy_rules::network_policy_all
fn policy_direction_allowed(peers: Option<&[NetworkPolicyPeer]>, ports: Option<&[NetworkPolicyPort]>) -> bool {
    let peers = peers.unwrap_or_default();
    let ports = ports.unwrap_or_default();
    if !network_policy_list_counts(peers.len(), ports.len()) {
        return false;
    }
    if !network_policy_all(peers, policy_peer_allowed) {
        return false;
    }
    network_policy_all(ports, policy_port_allowed)
}

// formal: blocked — Apply the original IPBlock selector and canonical network checks to the actual typed peer. | Kubernetes NetworkPolicyPeer and ipnet parser | Preserve optional blocks, original selector priority, canonical prefix and bounded ordered exclusions. | network_policy::typed_policy_rejects_unknown_and_preserves_raw_order
fn policy_peer_allowed(peer: &NetworkPolicyPeer) -> bool {
    let Some(block) = &peer.ip_block else { return true; };
    if !network_policy_block_selectors(peer.namespace_selector.is_some(), peer.pod_selector.is_some()) {
        return false;
    }
    let Ok(network) = block.cidr.parse::<ipnet::IpNet>() else { return false; };
    if !network_policy_cidr_canonical(&block.cidr, &network.to_string(), address_number(network.addr()), address_number(network.trunc().addr())) {
        return false;
    }
    let excluded = block.except.as_deref().unwrap_or_default();
    if !network_policy_list_counts(excluded.len(), 0) {
        return false;
    }
    network_policy_all(excluded, |raw| {
        let Ok(child) = raw.parse::<ipnet::IpNet>() else { return false; };
        if !network_policy_cidr_canonical(raw, &child.to_string(), address_number(child.addr()), address_number(child.trunc().addr())) {
            return false;
        }
        network_policy_exclusion(&block.cidr, raw, network.contains(&child))
    })
}

// formal: no decision — Project the exact typed IP address into its numeric representation. The truncation observation uses the same IP family.
fn address_number(address: std::net::IpAddr) -> u128 {
    match address {
        std::net::IpAddr::V4(value) => u32::from(value) as u128,
        std::net::IpAddr::V6(value) => u128::from(value),
    }
}

// formal: core — Apply the checked protocol and numeric range to the original optional Kubernetes port value. | agent_sandbox::network_policy_rules::network_policy_port_allowed
fn policy_port_allowed(port: &NetworkPolicyPort) -> bool {
    use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;
    let value = match &port.port {
        None => PolicyPort::Absent,
        Some(IntOrString::Int(number)) => PolicyPort::Number(*number),
        Some(IntOrString::String(_)) => PolicyPort::Named,
    };
    network_policy_port_allowed(port.protocol.as_deref(), value, port.end_port)
}

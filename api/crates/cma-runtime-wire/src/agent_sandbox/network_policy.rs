//! Operator-owned Template policy. The controller owns selectors and NetworkPolicies.
use k8s_openapi::api::networking::v1::{NetworkPolicyEgressRule, NetworkPolicyIngressRule};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::network_policy_rules::{network_policy_byte_count, network_policy_list_counts, network_policy_port_range};
use crate::{AdapterError, Result};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct NativeTemplateNetworkPolicy {
    ingress: Vec<NetworkPolicyIngressRule>,
    egress: Vec<NetworkPolicyEgressRule>,
}
// Kubernetes rules contain only strings, integer ports and structural selectors.
impl Eq for NativeTemplateNetworkPolicy {}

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
            // formal: core — Count the actual additional bytes up to the same fixed limit. | agent_sandbox::network_policy_rules::network_policy_byte_count
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.len = self.len.saturating_add(buf.len());
                if !network_policy_byte_count(self.len) {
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
        for (peers, ports) in self
            .ingress
            .iter()
            .map(|r| (&r.from, &r.ports))
            .chain(self.egress.iter().map(|r| (&r.to, &r.ports)))
        {
            if !network_policy_list_counts(
                peers.as_ref().map_or(0, Vec::len),
                ports.as_ref().map_or(0, Vec::len),
            ) {
                return Err(invalid());
            }
            for peer in peers.iter().flatten() {
                if let Some(block) = &peer.ip_block {
                    if peer.namespace_selector.is_some() || peer.pod_selector.is_some() {
                        return Err(invalid());
                    }
                    let network = block.cidr.parse::<ipnet::IpNet>().map_err(|_| invalid())?;
                    if network.to_string() != block.cidr
                        || network.trunc() != network
                        || !network_policy_list_counts(block.except.as_ref().map_or(0, Vec::len), 0)
                    {
                        return Err(invalid());
                    }
                    for raw in block.except.iter().flatten() {
                        let excluded = raw.parse::<ipnet::IpNet>().map_err(|_| invalid())?;
                        if excluded.to_string() != *raw
                            || excluded.trunc() != excluded
                            || !network.contains(&excluded)
                            || excluded == network
                        {
                            return Err(invalid());
                        }
                    }
                }
            }
            for port in ports.iter().flatten() {
                if port
                    .protocol
                    .as_deref()
                    .is_some_and(|p| !matches!(p, "TCP" | "UDP" | "SCTP"))
                {
                    return Err(invalid());
                }
                let number = match &port.port {
                    Some(k8s_openapi::apimachinery::pkg::util::intstr::IntOrString::Int(n)) => Some(*n),
                    None => None,
                    _ => return Err(invalid()),
                };
                if !network_policy_port_range(number, port.end_port) {
                    return Err(invalid());
                }
            }
        }
        Ok(())
    }
}

// formal: no decision — Preserve the original Wire rejected variant and detail.
fn rejected(detail: &str) -> AdapterError {
    AdapterError::Rejected(detail.into())
}

//! Operator-owned Template policy. The controller owns selectors and NetworkPolicies.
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

    pub(crate) fn validate(&self) -> Result<()> {
        struct ByteCounter {
            len: usize,
            limit: usize,
        }
        impl std::io::Write for ByteCounter {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.len = self.len.saturating_add(buf.len());
                if self.len > self.limit {
                    return Err(std::io::Error::other("oversized"));
                }
                Ok(buf.len())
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
        if self.ingress.len() > 64
            || self.egress.len() > 64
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
            if peers.as_ref().is_some_and(|v| v.len() > 64)
                || ports.as_ref().is_some_and(|v| v.len() > 64)
            {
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
                        || block.except.as_ref().is_some_and(|v| v.len() > 64)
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
                    Some(k8s_openapi::apimachinery::pkg::util::intstr::IntOrString::Int(n))
                        if (1..=65535).contains(n) =>
                    {
                        Some(*n)
                    }
                    None => None,
                    _ => return Err(invalid()),
                };
                if port
                    .end_port
                    .is_some_and(|end| number.is_none_or(|begin| end < begin || end > 65535))
                {
                    return Err(invalid());
                }
            }
        }
        Ok(())
    }
}

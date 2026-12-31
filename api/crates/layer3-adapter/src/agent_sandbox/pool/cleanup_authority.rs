//! Read the exact retained request fields from provider-owned records.
use std::collections::BTreeMap;

use cma_sandbox_contract::native_authority::ClaimField::{
    self, Absent, Count, Flag, Number, Present, Signed, Text,
};
use k8s_openapi::{
    api::networking::v1::{IPBlock, NetworkPolicyPeer, NetworkPolicyPort},
    apimachinery::pkg::{
        apis::meta::v1::{LabelSelector, LabelSelectorRequirement},
        util::intstr::IntOrString,
    },
};

use super::{
    NativeFsGroupChangePolicy, NativePoolBinding, NativePoolClaimRequest, NativePoolPodPolicy,
    NativePoolSpec,
};
use crate::agent_sandbox::NativeTemplateNetworkPolicy;
use crate::{HomeVolumeMode, HomeVolumePolicy, HomeVolumeRequest, RuntimeImage};

pub(super) fn request_fields(request: &NativePoolClaimRequest) -> Vec<ClaimField<'_>> {
    let mut fields = ClaimFields(Vec::new());
    fields.claim_request(request);
    fields.0
}

struct ClaimFields<'a>(Vec<ClaimField<'a>>);

impl<'a> ClaimFields<'a> {
    fn option<T>(&mut self, value: Option<T>, project: impl FnOnce(&mut Self, T)) {
        match value {
            Some(value) => {
                self.0.push(Present);
                project(self, value);
            }
            None => self.0.push(Absent),
        }
    }

    fn sequence<T>(&mut self, values: &'a [T], project: impl Fn(&mut Self, &'a T)) {
        self.0.push(Count(values.len()));
        for value in values {
            project(self, value);
        }
    }

    fn string_map(&mut self, values: &'a BTreeMap<String, String>) {
        self.0.push(Count(values.len()));
        for (key, value) in values {
            self.0.extend([Text(key), Text(value)]);
        }
    }

    fn home_policy(&mut self, policy: &'a HomeVolumePolicy) {
        let HomeVolumePolicy {
            mode,
            storage_class,
            capacity_gib,
            template_name,
            template_generation,
        } = policy;
        let mode = match mode {
            HomeVolumeMode::LegacySnapshot => 0,
            HomeVolumeMode::NativeVctEmptyV1 => 1,
            HomeVolumeMode::NativeVctFullHomeV2 => 2,
        };
        self.0.extend([
            Number(mode),
            Text(storage_class),
            Number(u64::from(*capacity_gib)),
            Text(template_name),
            Text(template_generation),
        ]);
    }

    fn home_request(&mut self, request: &'a HomeVolumeRequest) {
        let HomeVolumeRequest {
            volume_id,
            sandbox_id,
            policy,
            scope,
        } = request;
        self.0.extend([Text(volume_id), Text(sandbox_id)]);
        self.home_policy(policy);
        self.option(scope.as_ref(), |fields, scope| {
            fields.0.push(Text(scope.as_str()))
        });
    }

    fn claim_request(&mut self, request: &'a NativePoolClaimRequest) {
        let NativePoolClaimRequest {
            pool,
            home,
            runtime_generation,
        } = request;
        let NativePoolBinding {
            spec,
            pod_policy,
            name,
            uid,
            template_name,
            template_uid,
            config_sha256,
        } = pool;
        let NativePoolSpec {
            cold_canary,
            generation,
            image,
            cpu_millis,
            memory_mib,
            home: template_home,
        } = spec;
        let RuntimeImage { uri, labels } = image;
        self.0.extend([
            Number(*runtime_generation),
            Text(name),
            Text(uid),
            Text(template_name),
            Text(template_uid),
            Text(config_sha256),
            Flag(*cold_canary),
            Number(*generation),
            Text(uri),
            Number(u64::from(*cpu_millis)),
            Number(u64::from(*memory_mib)),
        ]);
        self.string_map(labels);
        self.home_policy(template_home);
        self.pod_policy(pod_policy);
        self.home_request(home);
    }

    fn pod_policy(&mut self, policy: &'a NativePoolPodPolicy) {
        let NativePoolPodPolicy {
            runtime_class,
            service_account,
            image_pull_secrets,
            template_network_policy,
            fs_group_change_policy,
        } = policy;
        self.0.push(Text(service_account));
        self.option(runtime_class.as_deref(), |fields, class| {
            fields.0.push(Text(class))
        });
        self.sequence(image_pull_secrets, |fields, secret| {
            fields.0.push(Text(secret))
        });
        self.option(template_network_policy.as_ref(), Self::network_policy);
        self.option(
            *fs_group_change_policy,
            |fields, NativeFsGroupChangePolicy::OnRootMismatch| {
                fields.0.push(Number(0));
            },
        );
    }

    fn network_policy(&mut self, policy: &'a NativeTemplateNetworkPolicy) {
        use k8s_openapi::api::networking::v1::{NetworkPolicyEgressRule, NetworkPolicyIngressRule};

        self.sequence(policy.ingress(), |fields, rule| {
            let NetworkPolicyIngressRule { from, ports } = rule;
            fields.option(from.as_deref(), |fields, peers| {
                fields.sequence(peers, Self::network_peer)
            });
            fields.option(ports.as_deref(), |fields, ports| {
                fields.sequence(ports, Self::network_port)
            });
        });
        self.sequence(policy.egress(), |fields, rule| {
            let NetworkPolicyEgressRule { to, ports } = rule;
            fields.option(to.as_deref(), |fields, peers| {
                fields.sequence(peers, Self::network_peer)
            });
            fields.option(ports.as_deref(), |fields, ports| {
                fields.sequence(ports, Self::network_port)
            });
        });
    }

    fn network_peer(&mut self, peer: &'a NetworkPolicyPeer) {
        let NetworkPolicyPeer {
            ip_block,
            namespace_selector,
            pod_selector,
        } = peer;
        self.option(ip_block.as_ref(), |fields, block| {
            let IPBlock { cidr, except } = block;
            fields.0.push(Text(cidr));
            fields.option(except.as_deref(), |fields, cidrs| {
                fields.sequence(cidrs, |fields, cidr| fields.0.push(Text(cidr)));
            });
        });
        self.option(namespace_selector.as_ref(), Self::label_selector);
        self.option(pod_selector.as_ref(), Self::label_selector);
    }

    fn label_selector(&mut self, selector: &'a LabelSelector) {
        let LabelSelector {
            match_expressions,
            match_labels,
        } = selector;
        self.option(match_labels.as_ref(), Self::string_map);
        self.option(match_expressions.as_deref(), |fields, expressions| {
            fields.sequence(expressions, |fields, expression| {
                let LabelSelectorRequirement {
                    key,
                    operator,
                    values,
                } = expression;
                fields.0.extend([Text(key), Text(operator)]);
                fields.option(values.as_deref(), |fields, values| {
                    fields.sequence(values, |fields, value| fields.0.push(Text(value)));
                });
            });
        });
    }

    fn network_port(&mut self, port: &'a NetworkPolicyPort) {
        let NetworkPolicyPort {
            end_port,
            port,
            protocol,
        } = port;
        self.option(*end_port, |fields, port| fields.0.push(Signed(port)));
        self.option(port.as_ref(), |fields, port| {
            fields.0.push(match port {
                IntOrString::Int(port) => Signed(*port),
                IntOrString::String(port) => Text(port),
            });
        });
        self.option(protocol.as_deref(), |fields, protocol| {
            fields.0.push(Text(protocol))
        });
    }
}

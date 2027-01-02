//! Read the exact retained request fields from provider-owned records.
use std::collections::BTreeMap;

use cma_sandbox_adapter::retained_native_identity::{
    append_claim_metadata, same_retained_cleanup, RetainedCleanupObservation,
};
use cma_sandbox_adapter::retained_native_request::{
    append_native_field_count, append_native_field_presence, append_native_label_pair,
    append_native_port, encode_native_request, NativeRequestHeader, NativeRequestParts,
    RetainedPort,
};
use cma_sandbox_contract::native_authority::{
    same_claim_fields,
    ClaimField::{self, Text},
};
use k8s_openapi::{
    api::networking::v1::{IPBlock, NetworkPolicyPeer, NetworkPolicyPort},
    apimachinery::pkg::{
        apis::meta::v1::{LabelSelector, LabelSelectorRequirement},
        util::intstr::IntOrString,
    },
};

use super::{
    NativeFsGroupChangePolicy, NativePoolBinding, NativePoolClaim, NativePoolClaimRequest,
    NativePoolCleanup, NativePoolPodPolicy, NativePoolSpec,
};
use crate::agent_sandbox::NativeTemplateNetworkPolicy;
use crate::RuntimeImage;

/// Borrow all authority fields of the original native request.
pub use request_fields as retained_native_request_fields;

// formal: no decision — Borrow the original request fields and the ordered k8s-openapi and BTreeMap observations for cma_sandbox_adapter::retained_native_request::encode_native_request.
pub fn request_fields(request: &NativePoolClaimRequest) -> Vec<ClaimField<'_>> {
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
    let NativePoolPodPolicy {
        runtime_class,
        service_account,
        image_pull_secrets,
        template_network_policy,
        fs_group_change_policy,
    } = pod_policy;
    let RuntimeImage { uri, labels } = image;
    let header = NativeRequestHeader {
        runtime_generation: *runtime_generation,
        name,
        uid,
        template_name,
        template_uid,
        config_sha256,
        cold_canary: *cold_canary,
        generation: *generation,
        uri,
        cpu_millis: *cpu_millis,
        memory_mib: *memory_mib,
    };
    let mut image_labels = ClaimFields(Vec::new());
    image_labels.string_map(labels);
    let network = template_network_policy.as_ref().map(|policy| {
        let mut fields = ClaimFields(Vec::new());
        fields.network_policy(policy);
        fields.0
    });
    encode_native_request(
        NativeRequestParts {
            header,
            template_home,
            service_account,
            runtime_class: runtime_class.as_deref(),
            image_pull_secrets,
            fs_group: fs_group_change_policy.map(|NativeFsGroupChangePolicy::OnRootMismatch| ()),
            home,
        },
        image_labels.0,
        network,
    )
}

/// Borrow the exact recorded Claim, including its own complete request.
// formal: no decision — Forward the original Claim metadata and nested request fields to cma_sandbox_adapter::retained_native_identity::append_claim_metadata.
pub fn retained_native_claim_fields(claim: &NativePoolClaim) -> Vec<ClaimField<'_>> {
    let NativePoolClaim {
        request,
        name,
        uid,
        resource_version,
        sandbox_name,
    } = claim;
    let mut fields = request_fields(request);
    append_claim_metadata(
        &mut fields,
        name,
        uid,
        resource_version,
        sandbox_name.as_deref(),
    );
    fields
}

/// Compare both complete original native requests.
// formal: no decision — Return cma_sandbox_contract::native_authority::same_claim_fields on the independently projected original requests.
pub fn retained_native_request_matches(
    left: &NativePoolClaimRequest,
    right: &NativePoolClaimRequest,
) -> bool {
    same_claim_fields(&request_fields(left), &request_fields(right))
}

/// Compare both recorded Claims and their own original native requests.
// formal: no decision — Return cma_sandbox_contract::native_authority::same_claim_fields on the independently projected original Claims.
pub fn retained_native_claim_matches(left: &NativePoolClaim, right: &NativePoolClaim) -> bool {
    same_claim_fields(
        &retained_native_claim_fields(left),
        &retained_native_claim_fields(right),
    )
}

/// Compare both original cleanup checkpoints, including the ordered member roster.
// formal: no decision — Return cma_sandbox_adapter::retained_native_identity::same_retained_cleanup on views of the two original observations.
pub fn retained_native_cleanup_matches(
    left: &NativePoolCleanup,
    right: &NativePoolCleanup,
) -> bool {
    same_retained_cleanup(
        retained_native_cleanup_observation(left).as_view(),
        retained_native_cleanup_observation(right).as_view(),
    )
}

/// Capture each original provider field stream once and borrow the ordered members.
// formal: no decision — Carry the original request projection, the separately optional Claim projection and the ordered member slice into cma_sandbox_adapter::retained_native_identity::RetainedCleanupObservation.
pub fn retained_native_cleanup_observation(
    cleanup: &NativePoolCleanup,
) -> RetainedCleanupObservation<'_> {
    let NativePoolCleanup {
        request,
        claim,
        members,
    } = cleanup;
    RetainedCleanupObservation {
        request: request_fields(request),
        recorded: claim.as_ref().map(retained_native_claim_fields),
        members,
    }
}

struct ClaimFields<'a>(Vec<ClaimField<'a>>);

impl<'a> ClaimFields<'a> {
    // formal: no decision — Forward the original presence to cma_sandbox_adapter::retained_native_request::append_native_field_presence and visit the contained value when present.
    fn option<T>(&mut self, value: Option<T>, project: impl FnOnce(&mut Self, T)) {
        append_native_field_presence(&mut self.0, value.is_some());
        if let Some(value) = value {
            project(self, value);
        }
    }

    // formal: no decision — Forward the slice length to cma_sandbox_adapter::retained_native_request::append_native_field_count and visit each original child in order.
    fn sequence<T>(&mut self, values: &'a [T], project: impl Fn(&mut Self, &'a T)) {
        append_native_field_count(&mut self.0, values.len());
        for value in values {
            project(self, value);
        }
    }

    // formal: no decision — Forward the count to cma_sandbox_adapter::retained_native_request::append_native_field_count and each original std::collections::BTreeMap entry to cma_sandbox_adapter::retained_native_request::append_native_label_pair.
    fn string_map(&mut self, values: &'a BTreeMap<String, String>) {
        append_native_field_count(&mut self.0, values.len());
        for (key, value) in values {
            append_native_label_pair(&mut self.0, key, value);
        }
    }

    // formal: no decision — Visit all original k8s_openapi::api::networking::v1::NetworkPolicyIngressRule and k8s_openapi::api::networking::v1::NetworkPolicyEgressRule peers and ports in order.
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

    // formal: no decision — Borrow every k8s_openapi::api::networking::v1::NetworkPolicyPeer field with its original presence and order.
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

    // formal: no decision — Borrow the original k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelector labels and ordered requirements, including optional values.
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

    // formal: no decision — Forward the exact end port, original integer or named port and protocol to cma_sandbox_adapter::retained_native_request::append_native_port.
    fn network_port(&mut self, port: &'a NetworkPolicyPort) {
        let NetworkPolicyPort {
            end_port,
            port,
            protocol,
        } = port;
        let start = port.as_ref().map(|port| match port {
            IntOrString::Int(port) => RetainedPort::Number(*port),
            IntOrString::String(port) => RetainedPort::Name(port),
        });
        append_native_port(&mut self.0, *end_port, start, protocol.as_deref());
    }
}

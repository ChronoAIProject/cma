//! Read the exact retained request fields from provider-owned records.
use std::collections::BTreeMap;

use cma_sandbox_adapter::retained_native_identity::{
    append_claim_metadata, same_retained_cleanup, RetainedCleanup,
};
use cma_sandbox_adapter::retained_native_request::{
    append_native_field_count, append_native_field_presence, append_native_fs_group,
    append_native_home_projection, append_native_label_pair, append_native_pod_prefix,
    append_native_policy_projection, append_native_port, append_native_request_fields,
    NativeRequestHeader, RetainedPort,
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

// formal: blocked — Borrow the complete ordered request, including typed network rules and image labels. | k8s-openapi and BTreeMap traversal | Walk both original typed collections in their existing order and use the checked field encoders. | boundary::retained_native_identity::native_provider_identity_matches_exact_typed_records
pub fn request_fields(request: &NativePoolClaimRequest) -> Vec<ClaimField<'_>> {
    let mut fields = ClaimFields(Vec::new());
    fields.claim_request(request);
    fields.0
}

/// Borrow the exact recorded Claim, including its own complete request.
// formal: blocked — Append the original Claim metadata to its nested request. | cross-crate forwarding | Project the original nested request and append every retained metadata field. | boundary::retained_native_identity::native_provider_identity_matches_exact_typed_records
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
// formal: blocked — Compare the full ordered authority streams of both original requests. | cross-crate forwarding | Project each original independently. | boundary::retained_native_identity::native_provider_identity_matches_exact_typed_records
pub fn retained_native_request_matches(
    left: &NativePoolClaimRequest,
    right: &NativePoolClaimRequest,
) -> bool {
    same_claim_fields(&request_fields(left), &request_fields(right))
}

/// Compare both recorded Claims and their own original native requests.
// formal: blocked — Compare both full recorded Claims in order. | cross-crate forwarding | Include the original nested request and every Claim metadata field. | boundary::retained_native_identity::native_provider_identity_matches_exact_typed_records
pub fn retained_native_claim_matches(left: &NativePoolClaim, right: &NativePoolClaim) -> bool {
    same_claim_fields(
        &retained_native_claim_fields(left),
        &retained_native_claim_fields(right),
    )
}

/// Compare both original cleanup checkpoints, including the ordered member roster.
// formal: blocked — Compare the current requests, optional recorded Claims and ordered members. | cross-crate forwarding | Use both original cleanup records and their original ordered members. | boundary::retained_native_identity::native_provider_identity_matches_exact_typed_records
pub fn retained_native_cleanup_matches(
    left: &NativePoolCleanup,
    right: &NativePoolCleanup,
) -> bool {
    let NativePoolCleanup {
        request,
        claim,
        members,
    } = left;
    let left_request = request_fields(request);
    let left_claim = claim.as_ref().map(retained_native_claim_fields);
    let left = RetainedCleanup {
        request: &left_request,
        recorded: left_claim.as_deref(),
        members,
    };

    let NativePoolCleanup {
        request,
        claim,
        members,
    } = right;
    let right_request = request_fields(request);
    let right_claim = claim.as_ref().map(retained_native_claim_fields);
    let right = RetainedCleanup {
        request: &right_request,
        recorded: right_claim.as_deref(),
        members,
    };

    same_retained_cleanup(left, right)
}

struct ClaimFields<'a>(Vec<ClaimField<'a>>);

impl<'a> ClaimFields<'a> {
    // formal: blocked — Record exact presence before encoding the original library child. | cross-crate forwarding | Forward the tag to the checked encoder and traverse the original optional value. | boundary::retained_native_identity::native_provider_identity_matches_exact_typed_records
    fn option<T>(&mut self, value: Option<T>, project: impl FnOnce(&mut Self, T)) {
        append_native_field_presence(&mut self.0, value.is_some());
        if let Some(value) = value {
            project(self, value);
        }
    }

    // formal: blocked — Record the count and visit every original child in order. | collection traversal | Record the slice length and encode all children in order. | boundary::retained_native_identity::native_provider_identity_matches_exact_typed_records
    fn sequence<T>(&mut self, values: &'a [T], project: impl Fn(&mut Self, &'a T)) {
        append_native_field_count(&mut self.0, values.len());
        for value in values {
            project(self, value);
        }
    }

    // formal: blocked — Borrow all map entries through the standard ordered iterator. | std::collections::BTreeMap | Encode the exact entry count and every ordered original key and value. | boundary::retained_native_identity::native_provider_identity_matches_exact_typed_records
    fn string_map(&mut self, values: &'a BTreeMap<String, String>) {
        append_native_field_count(&mut self.0, values.len());
        for (key, value) in values {
            append_native_label_pair(&mut self.0, key, value);
        }
    }

    // formal: blocked — Borrow and encode every original request coordinate. | cross-crate forwarding | Supply the actual binding, original template and allocated Home, original labels and original Pod policy. | boundary::retained_native_identity::native_provider_identity_matches_exact_typed_records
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
        append_native_request_fields(
            &mut self.0,
            NativeRequestHeader {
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
            },
        );
        self.string_map(labels);
        append_native_policy_projection(&mut self.0, template_home);
        self.pod_policy(pod_policy);
        append_native_home_projection(&mut self.0, home);
    }

    // formal: blocked — Borrow the actual Pod policy. | cross-crate forwarding and k8s-openapi | Retain account, runtime class, pull secrets, typed policy and explicit group setting. | boundary::retained_native_identity::native_provider_identity_matches_exact_typed_records
    fn pod_policy(&mut self, policy: &'a NativePoolPodPolicy) {
        let NativePoolPodPolicy {
            runtime_class,
            service_account,
            image_pull_secrets,
            template_network_policy,
            fs_group_change_policy,
        } = policy;
        append_native_pod_prefix(
            &mut self.0,
            service_account,
            runtime_class.as_deref(),
            image_pull_secrets,
        );
        self.option(template_network_policy.as_ref(), Self::network_policy);
        let group = fs_group_change_policy.map(|NativeFsGroupChangePolicy::OnRootMismatch| ());
        append_native_fs_group(&mut self.0, group);
    }

    // formal: blocked — Borrow both typed network policy lists in order. | k8s-openapi | Borrow the original direction, peers and ports with their presence and exact count. | boundary::retained_native_identity::native_provider_identity_matches_exact_typed_records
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

    // formal: blocked — Borrow every original peer field. | k8s-openapi | Keep the exact IP block and both independently optional selectors. | boundary::retained_native_identity::native_provider_identity_matches_exact_typed_records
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

    // formal: blocked — Borrow the original selector requirements and labels. | k8s-openapi and BTreeMap | Keep every ordered expression and its optional values, and all original label pairs. | boundary::retained_native_identity::native_provider_identity_matches_exact_typed_records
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

    // formal: blocked — Borrow the original typed port fields. | k8s-openapi | Send the actual integer or named port variant, exact end port and protocol to the checked encoder. | boundary::retained_native_identity::native_provider_identity_matches_exact_typed_records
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

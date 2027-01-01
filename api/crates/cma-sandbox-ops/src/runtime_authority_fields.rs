use std::collections::BTreeMap;

use k8s_openapi::{
    api::networking::v1::{IPBlock, NetworkPolicyPeer, NetworkPolicyPort},
    apimachinery::pkg::{
        apis::meta::v1::{LabelSelector, LabelSelectorRequirement},
        util::intstr::IntOrString,
    },
};
use layer2_core::sandbox::{SandboxHome, SandboxNativePool};
use layer3_adapter::{
    agent_sandbox::{
        NativeFsGroupChangePolicy, NativePoolBinding, NativePoolClaim, NativePoolClaimRequest,
        NativePoolCleanup, NativePoolHomeOrigin, NativePoolMember, NativePoolPodPolicy,
        NativePoolSpec, NativeTemplateNetworkPolicy,
    },
    HomeVolumeAttachment, HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest,
    RuntimeImage, SandboxCapacity, SandboxSpec,
};

use crate::runtime_authority_rules::AuthorityField::{
    self, Absent, Count, Flag, Number, Present, Signed, Text,
};

// Keep option presence and sequence length in the projection so that none,
// empty, and nested fields of adjacent records cannot be confused.
struct AuthorityFields<'a>(Vec<AuthorityField<'a>>);

impl<'a> AuthorityFields<'a> {
    // formal: blocked — Project Option presence and every present nested value into the exact authority sequence | runtime_authority_fields_rule
    fn option<T>(&mut self, value: Option<T>, project: impl FnOnce(&mut Self, T)) {
        match value {
            Some(value) => {
                self.0.push(Present);
                project(self, value);
            }
            None => self.0.push(Absent),
        }
    }

    // formal: blocked — Project a borrowed standard slice and its count, preserving every element in order | runtime_authority_fields_rule
    fn sequence<T>(&mut self, values: &'a [T], project: impl Fn(&mut Self, &'a T)) {
        self.0.push(Count(values.len()));
        for value in values {
            project(self, value);
        }
    }

    // formal: blocked — BTreeMap traversal supplies canonical key order and each exact key/value pair | runtime_authority_fields_rule
    fn string_map(&mut self, values: &'a BTreeMap<String, String>) {
        self.0.push(Count(values.len()));
        for (key, value) in values {
            self.0.extend([Text(key), Text(value)]);
        }
    }

    // formal: blocked — Borrow Home policy fields and project the external mode tag | runtime_authority_fields_rule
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

    // formal: blocked — Borrow the exact Home request and opaque provider scope from the Runtime Wire type | runtime_authority_fields_rule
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

    // formal: blocked — Borrow the Adapter receipt and its optional native authority | runtime_authority_fields_rule
    fn home_receipt(&mut self, receipt: &'a HomeVolumeReceipt) {
        let HomeVolumeReceipt {
            native_authority,
            volume_id,
            request_sha256,
            storage_reference,
            storage_generation,
        } = receipt;
        self.0.extend([
            Text(volume_id),
            Text(request_sha256),
            Text(storage_reference),
            Text(storage_generation),
        ]);
        self.option(native_authority.as_deref(), |fields, origin| {
            let NativePoolHomeOrigin {
                claim,
                sandbox_uid,
                pvc_uid,
            } = origin;
            fields.claim(claim);
            fields.0.extend([Text(sandbox_uid), Text(pvc_uid)]);
        });
    }

    // formal: blocked — Project all native claim request fields from the Adapter record | runtime_authority_fields_rule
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

    // formal: blocked — Borrow the whole Adapter claim and its optional assigned Sandbox name | runtime_authority_fields_rule
    fn claim(&mut self, claim: &'a NativePoolClaim) {
        let NativePoolClaim {
            request,
            name,
            uid,
            resource_version,
            sandbox_name,
        } = claim;
        self.claim_request(request);
        self.0
            .extend([Text(name), Text(uid), Text(resource_version)]);
        self.option(sandbox_name.as_deref(), |fields, name| {
            fields.0.push(Text(name))
        });
    }

    // formal: blocked — Project the native cleanup record, including absent claim and ordered member fields | runtime_authority_fields_rule
    fn cleanup(&mut self, cleanup: &'a NativePoolCleanup) {
        let NativePoolCleanup {
            request,
            claim,
            members,
        } = cleanup;
        self.claim_request(request);
        self.option(claim.as_ref(), Self::claim);
        self.sequence(members, |fields, member| {
            let NativePoolMember { pvc_uid, name, uid } = member;
            fields.0.extend([Text(name), Text(uid)]);
            fields.option(pvc_uid.as_deref(), |fields, uid| fields.0.push(Text(uid)));
        });
    }

    // formal: blocked — Project the Adapter Pod policy, preserving original options and pull-secret order | runtime_authority_fields_rule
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

    // formal: blocked — Adapter supplies the immutable ingress and egress slices in their persisted order | runtime_authority_fields_rule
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

    // formal: blocked — Project the Kubernetes peer and its three optional subrecords | runtime_authority_fields_rule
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

    // formal: blocked — Project the Kubernetes selector's map and ordered expression records | runtime_authority_fields_rule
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

    // formal: blocked — Project the Kubernetes IntOrString tag and the three optional port fields | runtime_authority_fields_rule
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

// formal: blocked — Project every field of the Runtime Wire image and its ordered labels. | RuntimeImage and BTreeMap | runtime_authority_fields_match | native_claim_cadence::native_home_canary_matches_exact_image_and_labels
pub(super) fn native_home_image_fields(image: &RuntimeImage) -> Vec<AuthorityField<'_>> {
    let RuntimeImage { uri, labels } = image;
    let mut fields = AuthorityFields(vec![Text(uri)]);
    fields.string_map(labels);
    fields.0
}

// formal: blocked — Flatten the original Runtime Wire Home request, including scope, for exact comparison. | HomeVolumeRequest | runtime_authority_fields_match | native_claim_cadence::native_home_authority_checks_the_original_request_and_cleanup
pub(super) fn native_home_request_fields(request: &HomeVolumeRequest) -> Vec<AuthorityField<'_>> {
    let mut fields = AuthorityFields(Vec::new());
    fields.home_request(request);
    fields.0
}

// formal: blocked — Flatten the original Adapter cleanup request, optional Claim and ordered members. | NativePoolCleanup | runtime_authority_fields_match | native_claim_cadence::native_home_authority_checks_the_original_request_and_cleanup
pub(super) fn native_home_cleanup_fields(cleanup: &NativePoolCleanup) -> Vec<AuthorityField<'_>> {
    let mut fields = AuthorityFields(Vec::new());
    fields.cleanup(cleanup);
    fields.0
}

// formal: blocked — Project the complete optional Layer 2 Home, retaining released, native, claim and cleanup data | runtime_authority_fields_rule
pub(super) fn sandbox_home_fields(home: Option<&SandboxHome>) -> Vec<AuthorityField<'_>> {
    let mut fields = AuthorityFields(Vec::new());
    fields.option(home, |fields, home| {
        let SandboxHome {
            request,
            receipt,
            released,
            native_pool,
        } = home;
        fields.0.push(Flag(*released));
        fields.home_request(request);
        fields.option(receipt.as_ref(), AuthorityFields::home_receipt);
        fields.option(native_pool.as_deref(), |fields, pool| {
            let SandboxNativePool {
                request,
                claim,
                cleanup,
                cleaned,
            } = pool;
            fields.0.push(Flag(*cleaned));
            fields.claim_request(request);
            fields.option(claim.as_ref(), AuthorityFields::claim);
            fields.option(cleanup.as_ref(), AuthorityFields::cleanup);
        });
    });
    fields.0
}

// formal: blocked — Project the actual Adapter spec, including the complete optional Home attachment | runtime_authority_fields_rule
pub(super) fn sandbox_spec_fields(spec: &SandboxSpec) -> Vec<AuthorityField<'_>> {
    let SandboxSpec {
        sandbox_id,
        capacity,
        runtime_image,
        environment,
        retained_journal_recovery,
        reaches,
        own_credential,
        home_directory,
        supervisor_program,
        timeout_seconds,
        created_by,
        home_volume,
        tool_proxy_url,
    } = spec;
    let SandboxCapacity {
        cpu_millis,
        memory_mib,
    } = capacity;
    let mut fields = AuthorityFields(vec![
        Text(sandbox_id),
        Number(u64::from(*cpu_millis)),
        Number(u64::from(*memory_mib)),
        Flag(*own_credential),
        Text(home_directory),
        Text(supervisor_program),
    ]);
    fields.option(runtime_image.as_deref(), |fields, image| {
        fields.0.push(Text(image))
    });
    fields.string_map(environment);
    fields.option(*retained_journal_recovery, |fields, recovery| {
        fields.0.push(Flag(recovery))
    });
    fields.sequence(reaches, |fields, reach| fields.0.push(Text(reach)));
    fields.option(*timeout_seconds, |fields, timeout| {
        fields.0.push(Number(timeout))
    });
    fields.option(created_by.as_deref(), |fields, creator| {
        fields.0.push(Text(creator))
    });
    fields.option(home_volume.as_deref(), |fields, home| {
        let HomeVolumeAttachment { request, receipt } = home;
        fields.home_request(request);
        fields.home_receipt(receipt);
    });
    fields.option(tool_proxy_url.as_deref(), |fields, url| {
        fields.0.push(Text(url))
    });
    fields.0
}

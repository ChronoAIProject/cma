use std::collections::BTreeMap;

use crate::{
    native_home_types::{NativeFsGroupChangePolicy, NativePoolBinding, NativePoolClaim, NativePoolClaimRequest, NativePoolHomeOrigin, NativePoolPodPolicy, NativePoolSpec, NativeTemplateNetworkPolicy},
    HomeSnapshotConversationIdentity, HomeSnapshotExportJobRequest, HomeSnapshotExportRequest,
    HomeSnapshotObservation, HomeSnapshotReceipt, HomeSnapshotRequest, HomeSnapshotViewReceipt,
    HomeVolumeAttachment, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest,
    RuntimeImage,
};
#[cfg(test)]
use crate::HomeVolumeMode;
use crate::{
    home_export_job_shape::ExportShapeField::{self, Count, Flag, Number, Presence, Text, Unsigned},
    home_volume_identity::home_policy_fields,
};
use k8s_openapi::{
    api::networking::v1::{IPBlock, NetworkPolicyPeer, NetworkPolicyPort},
    apimachinery::pkg::{
        apis::meta::v1::{LabelSelector, LabelSelectorRequirement},
        util::intstr::IntOrString,
    },
};

struct JobFields<'a>(Vec<ExportShapeField<'a>>);

impl<'a> JobFields<'a> {
    // formal: no decision — Project Option presence and every present nested value into the exact authority sequence
    fn option<T>(&mut self, value: Option<T>, project: impl FnOnce(&mut Self, T)) {
        match value {
            Some(value) => {
                self.0.push(Presence(true));
                project(self, value);
            }
            None => self.0.push(Presence(false)),
        }
    }

    // formal: no decision — Project a borrowed standard slice and its count, preserving every element in order
    fn sequence<T>(&mut self, values: &'a [T], project: impl Fn(&mut Self, &'a T)) {
        self.0.push(Count(values.len()));
        for value in values {
            project(self, value);
        }
    }

    // formal: no decision — BTreeMap traversal supplies canonical key order and each exact key/value pair
    fn string_map(&mut self, values: &'a BTreeMap<String, String>) {
        self.0.push(Count(values.len()));
        for (key, value) in values {
            self.0.extend([Text(key), Text(value)]);
        }
    }

    // formal: blocked — Borrow the original Home policy fields and the checked mode tag. | Sandbox Adapter home_policy_fields | Preserve every field and the three exact retained mode tags. | provider::home_volumes::export_authority_fields::raw_home_modes_keep_exact_tags
    fn home_policy(&mut self, policy: &'a HomeVolumePolicy) {
        self.0.extend(home_policy_fields(policy));
    }

    // formal: no decision — Borrow the exact Home request and opaque provider scope from the Runtime Wire type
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

    // formal: no decision — Borrow the Adapter receipt and its optional native authority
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

    // formal: no decision — Project all native claim request fields from the Adapter record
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
            Unsigned(*runtime_generation),
            Text(name),
            Text(uid),
            Text(template_name),
            Text(template_uid),
            Text(config_sha256),
            Flag(*cold_canary),
            Unsigned(*generation),
            Text(uri),
            Unsigned(u64::from(*cpu_millis)),
            Unsigned(u64::from(*memory_mib)),
        ]);
        self.string_map(labels);
        self.home_policy(template_home);
        self.pod_policy(pod_policy);
        self.home_request(home);
    }

    // formal: no decision — Borrow the whole Adapter claim and its optional assigned Sandbox name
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

    // formal: no decision — Project the Adapter Pod policy, preserving original options and pull-secret order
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
                fields.0.push(Unsigned(0));
            },
        );
    }

    // formal: no decision — Adapter supplies the immutable ingress and egress slices in their persisted order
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

    // formal: no decision — Project the Kubernetes peer and its three optional subrecords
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

    // formal: no decision — Project the Kubernetes selector's map and ordered expression records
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

    // formal: no decision — Project the Kubernetes IntOrString tag and the three optional port fields
    fn network_port(&mut self, port: &'a NetworkPolicyPort) {
        let NetworkPolicyPort {
            end_port,
            port,
            protocol,
        } = port;
        self.option(*end_port, |fields, port| {
            fields.0.push(Number(i64::from(port)))
        });
        self.option(port.as_ref(), |fields, port| {
            fields.0.push(network_port_field(port));
        });
        self.option(protocol.as_deref(), |fields, protocol| {
            fields.0.push(Text(protocol))
        });
    }
}

// formal: no decision — Project every typed snapshot export field, including the original capture timestamp.
pub(super) fn export_authority_fields(
    export: &HomeSnapshotExportRequest,
) -> Vec<ExportShapeField<'_>> {
    let HomeSnapshotExportRequest {
        snapshot,
        observation,
        runtime_generation,
        conversations,
    } = export;
    let HomeSnapshotObservation {
        receipt,
        captured_at,
        ready,
    } = observation;
    let HomeSnapshotReceipt {
        capture_id: observed_capture,
        request_sha256,
        snapshot_reference,
        snapshot_generation,
    } = receipt;
    let mut fields = JobFields(snapshot_authority_fields(snapshot));
    fields.0.extend([
        Text(observed_capture),
        Text(request_sha256),
        Text(snapshot_reference),
        Text(snapshot_generation),
        Flag(*ready),
        Unsigned(*runtime_generation),
    ]);
    fields.option(captured_at.as_deref(), |fields, value| {
        fields.0.push(Text(value))
    });
    fields.sequence(conversations, |fields, identity| {
        let HomeSnapshotConversationIdentity {
            agent_id,
            conversation_id,
        } = identity;
        fields.0.extend([Text(agent_id), Text(conversation_id)]);
    });
    fields.0
}

// formal: no decision — Project the original export and every exporter job attempt field.
pub(super) fn export_job_authority_fields(
    request: &HomeSnapshotExportJobRequest,
) -> Vec<ExportShapeField<'_>> {
    let HomeSnapshotExportJobRequest {
        export,
        view,
        attempt,
        image,
    } = request;
    let HomeSnapshotViewReceipt {
        request_sha256,
        volume_reference,
        volume_generation,
    } = view;
    let mut fields = export_authority_fields(export);
    fields.extend([
        Text(request_sha256),
        Text(volume_reference),
        Text(volume_generation),
        Unsigned(*attempt),
        Text(image),
    ]);
    fields
}

// formal: no decision — Borrow the exact snapshot request and original source Home custody.
pub(super) fn snapshot_authority_fields(
    request: &HomeSnapshotRequest,
) -> Vec<ExportShapeField<'_>> {
    let HomeSnapshotRequest {
        capture_id,
        epoch,
        home,
        snapshot_class,
    } = request;
    let HomeVolumeAttachment { request, receipt } = home;
    let mut fields = JobFields(vec![
        Text(capture_id),
        Unsigned(*epoch),
        Text(snapshot_class),
    ]);
    fields.home_request(request);
    fields.home_receipt(receipt);
    fields.0
}

// formal: blocked — Preserve the source port variant and exact payload. | Kubernetes IntOrString | Numeric and named ports remain distinct even if they have the same printed value. | provider::home_volumes::export_authority_fields::raw_network_ports_keep_variants_and_payloads
fn network_port_field(port: &IntOrString) -> ExportShapeField<'_> {
    match port {
        IntOrString::Int(port) => Number(i64::from(*port)),
        IntOrString::String(port) => Text(port),
    }
}

#[cfg(test)]
#[test]
fn raw_network_ports_keep_variants_and_payloads() {
    assert!(matches!(
        network_port_field(&IntOrString::Int(8080)),
        Number(8080)
    ));
    assert!(
        matches!(network_port_field(&IntOrString::Int(i32::MIN)), Number(value) if value == i64::from(i32::MIN))
    );
    assert!(matches!(
        network_port_field(&IntOrString::String("8080".into())),
        Text("8080")
    ));
    assert!(matches!(
        network_port_field(&IntOrString::String("http".into())),
        Text("http")
    ));
}

#[cfg(test)]
#[test]
fn raw_home_modes_keep_exact_tags() {
    for (mode, expected) in [
        (HomeVolumeMode::LegacySnapshot, 0),
        (HomeVolumeMode::NativeVctEmptyV1, 1),
        (HomeVolumeMode::NativeVctFullHomeV2, 2),
    ] {
        let policy = HomeVolumePolicy {
            mode,
            storage_class: "storage".into(),
            capacity_gib: 21,
            template_name: "template".into(),
            template_generation: "generation".into(),
        };
        let mut fields = JobFields(Vec::new());
        fields.home_policy(&policy);
        assert!(matches!(
            fields.0.as_slice(),
            [Unsigned(actual), Text("storage"), Unsigned(21), Text("template"), Text("generation")]
            if *actual == expected
        ));
    }
}

// formal: no decision — Borrow every field of the original provider receipt.
pub(super) fn home_receipt_fields(receipt: &HomeVolumeReceipt) -> Vec<ExportShapeField<'_>> {
    let mut fields = JobFields(Vec::new());
    fields.home_receipt(receipt);
    fields.0
}

// formal: no decision — Borrow each field of the original request and its physical receipt.
pub(super) fn home_attachment_fields(home: &HomeVolumeAttachment) -> Vec<ExportShapeField<'_>> {
    let HomeVolumeAttachment { request, receipt } = home;
    let mut fields = JobFields(Vec::new());
    fields.home_request(request);
    fields.home_receipt(receipt);
    fields.0
}

// formal: no decision — Project every retained Create rollback field, including both complete optional Claim records.
pub(crate) fn rollback_authority_fields(
    rollback: &crate::create_allocation::CreateAllocationRollback,
) -> Vec<ExportShapeField<'_>> {
    use crate::create_allocation::{CreateAllocation, CreateAllocationClaim, CreateAllocationRollback};
    let CreateAllocationRollback {
        allocation,
        owner_member,
        owner_epoch,
        write_fence,
        action_key,
        original_runtime,
        native_claim,
    } = rollback;
    let CreateAllocation {
        sandbox_id,
        allocation_id,
        operation_id,
        originating_fence,
        runtime_generation,
    } = allocation;
    let mut fields = JobFields(vec![
        Text(sandbox_id),
        Text(allocation_id),
        Text(operation_id),
        Unsigned(*originating_fence),
        Unsigned(*runtime_generation),
        Text(owner_member),
        Unsigned(*owner_epoch),
        Unsigned(*write_fence),
        Text(action_key),
    ]);
    fields.option(original_runtime.as_ref(), |fields, runtime| {
        fields.0.push(Text(runtime.as_str()));
    });
    fields.option(native_claim.as_deref(), |fields, claim| {
        let CreateAllocationClaim { request, recorded } = claim;
        fields.claim_request(request);
        fields.option(recorded.as_ref(), JobFields::claim);
    });
    fields.0
}

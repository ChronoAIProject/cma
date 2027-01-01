use cma_runtime_wire::provider_finality::provider_request_digest;
use cma_sandbox_contract::{
    agent_sandbox::model_pod_binding::PodBinding,
    conversation_observation::{ConversationDescriptionSource, ConversationMetadata},
    create_allocation::{AllocationObject, AllocationPost, AllocationResource, CreateAllocation},
    file_read_diagnostics::TransportPhase,
    home_finality::HomeCleanupScope,
    home_snapshot_job::HomeSnapshotExportJobPhase,
    released_runtime::StaleReleasedRuntime,
    runtime::{
        RuntimeAdoptionRequest, RuntimeLifecycle, RuntimeObservation, RuntimeProvisionRequest,
        RuntimeTransitionAction, RuntimeTransitionPermit, SandboxCapacity, SandboxSpec,
    },
    runtime_recovery::{RecoveryConversation, RecoveryConversationHistory},
    runtime_startup_policy::RetainedStartupPolicyPredecessor,
    sandbox_metrics::{PhysicalSeries, Sample, SourceMetric},
    workspace_removal::WorkspaceRemovalOutcome,
    DesktopFrame,
};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeMap, error::Error, fmt::Debug};

fn assert_json<T: Serialize + DeserializeOwned + PartialEq + Debug>(value: T, literal: &str) {
    assert_eq!(serde_json::to_string(&value).unwrap(), literal);
    assert_eq!(serde_json::from_str::<T>(literal).unwrap(), value);
}

fn reject_field_changes<T: DeserializeOwned>(literal: &str, required: &[&str], deny_extra: bool) {
    let valid: Value = serde_json::from_str(literal).unwrap();
    for field in required {
        let mut missing = valid.clone();
        assert!(missing.as_object_mut().unwrap().remove(*field).is_some());
        assert!(
            serde_json::from_value::<T>(missing).is_err(),
            "missing {field}"
        );

        let mut renamed = valid.clone();
        let entry = renamed.as_object_mut().unwrap().remove(*field).unwrap();
        renamed[format!(" {field}")] = entry;
        assert!(
            serde_json::from_value::<T>(renamed).is_err(),
            "renamed {field}"
        );
    }
    let mut extra = valid;
    extra["future_field"] = json!(31);
    assert_eq!(serde_json::from_value::<T>(extra).is_err(), deny_extra);
}

#[test]
fn allocation_values_pin_json_fields_and_tags() {
    let allocation = r#"{"sandbox_id":"sandbox-fixture","allocation_id":"allocation-fixture","operation_id":"op-fixture","originating_fence":9,"runtime_generation":11}"#;
    assert_json(
        CreateAllocation {
            sandbox_id: "sandbox-fixture".into(),
            allocation_id: "allocation-fixture".into(),
            operation_id: "op-fixture".into(),
            originating_fence: 9,
            runtime_generation: 11,
        },
        allocation,
    );
    reject_field_changes::<CreateAllocation>(
        allocation,
        &[
            "sandbox_id",
            "allocation_id",
            "operation_id",
            "originating_fence",
            "runtime_generation",
        ],
        true,
    );
    let object = r#"{"uid":"fixture-uid","resource_version":"fixture-revision"}"#;
    assert_json(
        AllocationObject {
            uid: "fixture-uid".into(),
            resource_version: "fixture-revision".into(),
        },
        object,
    );
    reject_field_changes::<AllocationObject>(object, &["uid", "resource_version"], true);
    assert_json(AllocationResource::Sandbox, r#""sandbox""#);
    assert_json(AllocationResource::Claim, r#""claim""#);
    assert!(serde_json::from_str::<AllocationResource>(r#""Sandbox""#).is_err());
}

#[test]
fn allocation_post_keeps_its_stored_shape_and_provider_marker() {
    let allocation = r#"{"sandbox_id":"sandbox-fixture","allocation_id":"allocation-fixture","operation_id":"op-fixture","originating_fence":9,"runtime_generation":11}"#;
    let scope = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    for (resource, tag, marker) in [
        (
            AllocationResource::Sandbox,
            "sandbox",
            "fc2f3187a36216766a80b8f99803ac9932e870a6b63bd86c714115a45550b22a",
        ),
        (
            AllocationResource::Claim,
            "claim",
            "5199dc50b0b96942244fcd8b0f8cc00bed347a05a3902597fd7fc2802e7b97d9",
        ),
    ] {
        let post = AllocationPost {
            allocation: serde_json::from_str(allocation).unwrap(),
            scope: serde_json::from_value(json!(scope)).unwrap(),
            namespace: "fixture-namespace".into(),
            resource,
            name: "fixture-object".into(),
            request_digest: "fixture-request-digest".into(),
        };
        let literal = format!(
            r#"{{"allocation":{allocation},"scope":"{scope}","namespace":"fixture-namespace","resource":"{tag}","name":"fixture-object","request_digest":"fixture-request-digest"}}"#,
        );
        assert_eq!(provider_request_digest(&post).unwrap(), marker);
        assert_json(post, &literal);
        reject_field_changes::<AllocationPost>(
            &literal,
            &[
                "allocation",
                "scope",
                "namespace",
                "resource",
                "name",
                "request_digest",
            ],
            true,
        );
    }
}

#[test]
fn pod_binding_keeps_required_fields_and_optional_observations() {
    let minimal = r#"{"sandbox_name":"sandbox-fixture","sandbox_uid":"sandbox-uid","pod_name":"pod-fixture","pod_uid":"pod-uid","pod_ip":"192.0.2.8"}"#;
    let binding = PodBinding {
        sandbox_name: "sandbox-fixture".into(),
        sandbox_uid: "sandbox-uid".into(),
        pod_name: "pod-fixture".into(),
        pod_uid: "pod-uid".into(),
        pod_ip: "192.0.2.8".parse().unwrap(),
        runtime_generation: None,
        runtime_container_id: None,
        runtime_restart_count: None,
    };
    assert_json(binding.clone(), minimal);
    reject_field_changes::<PodBinding>(
        minimal,
        &[
            "sandbox_name",
            "sandbox_uid",
            "pod_name",
            "pod_uid",
            "pod_ip",
        ],
        false,
    );

    let present = r#"{"sandbox_name":"sandbox-fixture","sandbox_uid":"sandbox-uid","pod_name":"pod-fixture","pod_uid":"pod-uid","pod_ip":"192.0.2.8","runtime_generation":7,"runtime_container_id":"container-fixture","runtime_restart_count":2}"#;
    assert_json(
        PodBinding {
            runtime_generation: Some(7),
            runtime_container_id: Some("container-fixture".into()),
            runtime_restart_count: Some(2),
            ..binding
        },
        present,
    );

    let present: Value = serde_json::from_str(present).unwrap();
    for field in [
        "runtime_generation",
        "runtime_container_id",
        "runtime_restart_count",
    ] {
        let mut missing = present.clone();
        missing.as_object_mut().unwrap().remove(field).unwrap();
        let mut null = present.clone();
        null[field] = Value::Null;
        let missing: PodBinding = serde_json::from_value(missing.clone()).unwrap();
        assert_eq!(missing, serde_json::from_value::<PodBinding>(null).unwrap());
        let encoded = serde_json::to_value(missing).unwrap();
        assert!(encoded.get(field).is_none());
        for (other, value) in present.as_object().unwrap() {
            if field != other {
                assert_eq!(&encoded[other], value);
            }
        }
    }
}

#[test]
fn runtime_values_pin_capacity_defaults_and_retained_permits() {
    let capacity = r#"{"cpu_millis":1000,"memory_mib":1024}"#;
    assert_json(SandboxCapacity::default(), capacity);
    reject_field_changes::<SandboxCapacity>(capacity, &["cpu_millis", "memory_mib"], true);
    let lifecycle = r#"{"state":"Starting"}"#;
    assert_json(
        RuntimeLifecycle {
            state: "Starting".into(),
            reason: None,
        },
        lifecycle,
    );
    reject_field_changes::<RuntimeLifecycle>(lifecycle, &["state"], true);
    assert_json(
        RuntimeLifecycle {
            state: "Terminating".into(),
            reason: Some("fixture-reason".into()),
        },
        r#"{"state":"Terminating","reason":"fixture-reason"}"#,
    );
    assert_eq!(
        serde_json::from_str::<RuntimeLifecycle>(r#"{"state":"Starting","reason":null}"#).unwrap(),
        RuntimeLifecycle {
            state: "Starting".into(),
            reason: None
        },
    );

    assert_json(RuntimeTransitionAction::Suspend, r#""suspend""#);
    assert_json(RuntimeTransitionAction::Resume, r#""resume""#);
    let permit = r#"{"runtime":"runtime-fixture","generation":7,"controller_uid":"uid-fixture","resource_version":"revision-fixture","operation_id":"op-fixture","action":"resume"}"#;
    assert_json(
        RuntimeTransitionPermit {
            runtime: String::from("runtime-fixture"),
            generation: 7,
            controller_uid: "uid-fixture".into(),
            resource_version: "revision-fixture".into(),
            operation_id: "op-fixture".into(),
            action: RuntimeTransitionAction::Resume,
        },
        permit,
    );
    reject_field_changes::<RuntimeTransitionPermit<String>>(
        permit,
        &[
            "runtime",
            "generation",
            "controller_uid",
            "resource_version",
            "operation_id",
            "action",
        ],
        true,
    );

    let observation = r#"{"sandbox_id":"sandbox-fixture","generation":7,"handle":"runtime-fixture","image_sha256":"fixture-image","spec_fingerprint":"fixture-spec","runtime_contract":"4","lifecycle":{"state":"Running"}}"#;
    assert_json(
        RuntimeObservation {
            sandbox_id: "sandbox-fixture".into(),
            generation: 7,
            handle: String::from("runtime-fixture"),
            image_sha256: "fixture-image".into(),
            spec_fingerprint: "fixture-spec".into(),
            runtime_contract: "4".into(),
            lifecycle: RuntimeLifecycle {
                state: "Running".into(),
                reason: None,
            },
        },
        observation,
    );
    reject_field_changes::<RuntimeObservation<String>>(
        observation,
        &[
            "sandbox_id",
            "generation",
            "handle",
            "image_sha256",
            "spec_fingerprint",
            "runtime_contract",
            "lifecycle",
        ],
        true,
    );
}

#[test]
fn provisioning_and_adoption_keep_recorded_fields_and_omit_request_local_authority() {
    type Provision = RuntimeProvisionRequest<String, u64>;
    let spec = SandboxSpec {
        sandbox_id: "sandbox-example".into(),
        home_volume: Some(Box::new("home-example".to_owned())),
        ..SandboxSpec::default()
    };
    let expected_spec = concat!(
        r#"{"sandbox_id":"sandbox-example","capacity":{"cpu_millis":1000,"memory_mib":1024},"#,
        r#""environment":{},"reaches":[],"own_credential":false,"home_directory":"/home/cma","#,
        r#""supervisor_program":"/usr/local/bin/layer4-runtime","home_volume":"home-example"}"#,
    );
    assert_json(spec.clone(), expected_spec);
    let expected_provision = format!(
        r#"{{"native_allocation_key":"allocation-example","generation":4,"spec":{expected_spec}}}"#,
    );
    let persisted =
        Provision::new(4, spec.clone()).with_native_allocation_key("allocation-example".into());
    assert_json(persisted.clone(), &expected_provision);
    let mut effective = persisted.with_released(37);
    effective.funded_until = Some(71);
    effective.native_canary_image = Some(cma_runtime_wire::runtime::RuntimeImage {
        uri: "runtime-example".into(),
        labels: BTreeMap::new(),
    });
    assert_eq!(effective.released, Some(37));
    assert_eq!(
        serde_json::to_string(&effective).unwrap(),
        expected_provision
    );
    reject_field_changes::<Provision>(&expected_provision, &["generation", "spec"], true);

    let expected_adoption = format!(
        r#"{{"generation":4,"handle":"runtime-example","spec":{expected_spec},"expected_image":"image-example"}}"#,
    );
    let adoption = RuntimeAdoptionRequest::new(4, String::from("runtime-example"), spec);
    assert_eq!(adoption.expected_image, None);
    assert_json(
        adoption.with_expected_image("image-example"),
        &expected_adoption,
    );
    reject_field_changes::<RuntimeAdoptionRequest<String, String>>(
        &expected_adoption,
        &["generation", "handle", "spec"],
        true,
    );
}

#[test]
fn recovery_and_startup_values_pin_the_stored_shape() {
    let conversation = r#"{"agentId":"agent-fixture","conversationId":"conversation-fixture"}"#;
    assert_json(
        RecoveryConversation {
            agent_id: "agent-fixture".into(),
            conversation_id: "conversation-fixture".into(),
        },
        conversation,
    );
    reject_field_changes::<RecoveryConversation>(
        conversation,
        &["agentId", "conversationId"],
        true,
    );

    let history = r#"{"agentId":"agent-fixture","conversationId":"conversation-fixture","historySha256":"fixture-history"}"#;
    assert_json(
        RecoveryConversationHistory {
            agent_id: "agent-fixture".into(),
            conversation_id: "conversation-fixture".into(),
            history_sha256: "fixture-history".into(),
        },
        history,
    );
    reject_field_changes::<RecoveryConversationHistory>(
        history,
        &["agentId", "conversationId", "historySha256"],
        true,
    );
    let predecessor = r#"{"uid":"uid-fixture","resource_version":"revision-fixture","request_sha256":"fixture-request","home_identity":"fixture-home","image":"fixture-image","generation":3,"journal_recovery":false}"#;
    assert_json(
        RetainedStartupPolicyPredecessor {
            uid: "uid-fixture".into(),
            resource_version: "revision-fixture".into(),
            request_sha256: "fixture-request".into(),
            home_identity: "fixture-home".into(),
            image: "fixture-image".into(),
            generation: 3,
            journal_recovery: false,
        },
        predecessor,
    );
    reject_field_changes::<RetainedStartupPolicyPredecessor>(
        predecessor,
        &[
            "uid",
            "resource_version",
            "request_sha256",
            "home_identity",
            "image",
            "generation",
            "journal_recovery",
        ],
        true,
    );
}

#[test]
fn observation_tags_and_stale_release_error_keep_exact_spelling() {
    assert_json(
        ConversationDescriptionSource::ProviderTitle,
        r#""provider_title""#,
    );
    assert_json(
        ConversationDescriptionSource::PromptPreview,
        r#""prompt_preview""#,
    );
    assert_eq!(
        ConversationMetadata::default(),
        ConversationMetadata {
            working_directory: None,
            description: None,
            description_source: None,
            description_input: None,
        }
    );
    assert_json(HomeCleanupScope::NamespacedClaim, r#""namespaced_claim""#);
    assert_json(HomeSnapshotExportJobPhase::Pending, r#""pending""#);
    assert_json(HomeSnapshotExportJobPhase::Exporting, r#""exporting""#);
    assert_json(HomeSnapshotExportJobPhase::Ready, r#""ready""#);
    assert_json(HomeSnapshotExportJobPhase::Failed, r#""failed""#);
    assert_json(
        WorkspaceRemovalOutcome::CurrentlyAbsent,
        r#""currently_absent""#,
    );
    assert_json(
        WorkspaceRemovalOutcome::SuccessorPresent,
        r#""successor_present""#,
    );

    assert_eq!(
        StaleReleasedRuntime.to_string(),
        "the released runtime changed; retry against the current release"
    );
    assert!(StaleReleasedRuntime.source().is_none());
    assert_eq!(format!("{StaleReleasedRuntime:?}"), "StaleReleasedRuntime");
}

#[test]
fn metrics_series_keep_names_labels_sample_order_and_nulls() {
    let names = [
        (SourceMetric::CpuCounter, r#""cpu_counter""#),
        (SourceMetric::WorkingSet, r#""working_set""#),
        (SourceMetric::VolumeUsed, r#""pvc_used""#),
        (SourceMetric::VolumeCapacity, r#""pvc_capacity""#),
    ];
    assert_eq!(SourceMetric::ALL, names.map(|(metric, _)| metric));
    for (index, (metric, literal)) in names.into_iter().enumerate() {
        assert_json(metric, literal);
        for (other_index, (other, _)) in names.into_iter().enumerate() {
            assert_eq!(metric.cmp(&other), index.cmp(&other_index));
            assert_eq!(metric.partial_cmp(&other), Some(index.cmp(&other_index)));
        }
    }
    assert!(serde_json::from_str::<SourceMetric>(r#""volume_used""#).is_err());
    assert_json(
        Sample {
            at: 3.25,
            value: None,
        },
        r#"{"at":3.25,"value":null}"#,
    );
    reject_field_changes::<Sample>(r#"{"at":3.25,"value":null}"#, &["at"], true);
    assert_eq!(
        serde_json::from_str::<Sample>(r#"{"at":3.25}"#).unwrap(),
        Sample {
            at: 3.25,
            value: None
        }
    );
    let series = r#"{"metric":"pvc_used","name":"fixture-series","labels":{"pod":"fixture-pod","pvc_uid":"fixture-pvc"},"samples":[{"at":1.5,"value":7.75},{"at":3.25,"value":null}]}"#;
    assert_json(
        PhysicalSeries {
            metric: SourceMetric::VolumeUsed,
            name: "fixture-series".into(),
            labels: BTreeMap::from([
                ("pvc_uid".into(), "fixture-pvc".into()),
                ("pod".into(), "fixture-pod".into()),
            ]),
            samples: vec![
                Sample {
                    at: 1.5,
                    value: Some(7.75),
                },
                Sample {
                    at: 3.25,
                    value: None,
                },
            ],
        },
        series,
    );
    reject_field_changes::<PhysicalSeries>(series, &["metric", "name", "labels", "samples"], true);
}

#[test]
fn desktop_frames_keep_their_variants_and_payloads() {
    let cases = [
        (
            DesktopFrame::Binary(vec![1, 97, 255]),
            "Binary([1, 97, 255])",
        ),
        (
            DesktopFrame::Text(" fixture ".into()),
            r#"Text(" fixture ")"#,
        ),
        (DesktopFrame::Ping(vec![2, 98]), "Ping([2, 98])"),
        (DesktopFrame::Pong(vec![3, 99]), "Pong([3, 99])"),
        (DesktopFrame::Close, "Close"),
    ];
    for (index, (frame, debug)) in cases.iter().enumerate() {
        assert_eq!(format!("{frame:?}"), *debug);
        assert_eq!(&DesktopFrame::clone(frame), frame);
        for (other_index, (other, _)) in cases.iter().enumerate() {
            assert_eq!(frame == other, index == other_index);
        }
    }
}

#[test]
fn file_read_transport_phase_keeps_its_variants_and_copy_traits() {
    fn require_copy_clone<T: Copy + Clone + Send + Sync + 'static>() {}
    fn clone_via<T: Clone>(value: &T) -> T {
        value.clone()
    }
    fn tag(phase: TransportPhase) -> &'static str {
        match phase {
            TransportPhase::Endpoint => "endpoint",
            TransportPhase::Control => "control",
        }
    }

    require_copy_clone::<TransportPhase>();
    for (phase, expected, index) in [
        (TransportPhase::Endpoint, "endpoint", 0),
        (TransportPhase::Control, "control", 1),
    ] {
        assert_eq!(phase as usize, index);
        assert_eq!(tag(phase), expected);
        assert_eq!(tag(clone_via(&phase)), expected);
    }
}

use cma_usage::{
    allocated_stream_records::{hash, ResourceSnapshot},
    measured_export_records::{FactHead, MeasuredStream},
    measured_freeze::MeasuredManifest,
    measured_replay::{
        decode_previous_measured_evidence, MeasuredReplayInput, MeasuredReplayReadError,
    },
    sandbox_metrics::Binding,
    sandbox_usage_evidence::{freeze_measured, ExpectedMinute},
};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Input {
    stream: MeasuredStream,
    minute: u64,
    resource: ResourceSnapshot,
    bindings: Vec<Binding>,
}

fn stream() -> MeasuredStream {
    MeasuredStream {
        id: "00000000-0000-4000-8000-000000000001".into(),
        source_stream: "00000000-0000-4000-8000-000000000002".into(),
        source_epoch: "00000000-0000-4000-8000-000000000003".into(),
        namespace: "fixture-namespace".into(),
        owner: "fixture-owner".into(),
        owner_issuer: "fixture-issuer".into(),
        sandbox_id: "fixture-sandbox".into(),
        capture_start: 60,
        tracking_started_at: 60,
        next_minute: 120,
        replay_minute: 60,
        replay_turn: true,
        sequence: 1,
        previous_digest: Some("fixture-previous".into()),
    }
}

fn manifest(stream: &MeasuredStream, fact_minute: u64) -> MeasuredManifest<Input> {
    let resource = ResourceSnapshot {
        home_id: Some("fixture-home".into()),
        home_generation: Some("fixture-generation".into()),
        ..ResourceSnapshot::default()
    };
    let frozen = freeze_measured(
        ExpectedMinute {
            sandbox_id: stream.sandbox_id.clone(),
            owner: stream.owner.clone(),
            bucket_start: fact_minute,
            compute: vec![],
            home: vec![],
        },
        vec![],
        vec![],
        true,
    )
    .unwrap();
    MeasuredManifest {
        version: 1,
        retained_from: None,
        input: Input {
            stream: stream.clone(),
            minute: 60,
            resource,
            bindings: vec![],
        },
        frozen: Some(frozen),
        hold: None,
        rejected_samples: vec![],
        rejected_sample_bits: vec![],
    }
}

fn encode(manifest: &MeasuredManifest<Input>) -> (Vec<u8>, FactHead<ResourceSnapshot>) {
    let bytes = serde_json::to_vec(manifest).unwrap();
    let resource = manifest.input.resource.clone();
    let fact = manifest.frozen.as_ref().unwrap().fact();
    let input_digest = hash(&serde_json::to_vec(&(fact, &resource)).unwrap());
    let head = FactHead {
        fact_id: "fixture-fact".into(),
        revision: 1,
        event_id: "fixture-event".into(),
        digest: "fixture-head".into(),
        evidence_id: hash(&bytes),
        input_digest,
        resource,
    };
    (bytes, head)
}

fn fields(input: &Input) -> MeasuredReplayInput<'_> {
    MeasuredReplayInput {
        minute: input.minute,
        stream: &input.stream,
        resource: &input.resource,
        bindings: &input.bindings,
    }
}

#[test]
fn retained_replay_checks_both_exact_digests_before_reading_support() {
    let stream = stream();
    let manifest = manifest(&stream, 60);
    let (bytes, head) = encode(&manifest);

    let decoded =
        decode_previous_measured_evidence(&bytes, &stream, 60, &head, fields, |_| Vec::new())
            .unwrap();
    assert_eq!(decoded.fact, *manifest.frozen.as_ref().unwrap().fact());
    assert!(decoded.observations.is_empty());

    let mut changed_bytes = bytes.clone();
    changed_bytes.push(b' ');
    assert!(matches!(
        decode_previous_measured_evidence(&changed_bytes, &stream, 60, &head, fields, |_| {
            panic!("a manifest with different bytes must not read support")
        }),
        Err(MeasuredReplayReadError::Corrupt)
    ));
    let wrong_head = FactHead {
        input_digest: "different".into(),
        ..head
    };
    assert!(matches!(
        decode_previous_measured_evidence(&bytes, &stream, 60, &wrong_head, fields, |_| {
            panic!("different frozen fact bytes must not read support")
        }),
        Err(MeasuredReplayReadError::Corrupt)
    ));
}

#[test]
fn a_matching_digest_cannot_authorize_a_different_issuer_sandbox_or_bucket() {
    let stream = stream();
    let mut issuer = manifest(&stream, 60);
    issuer.input.stream.owner_issuer = "foreign-issuer".into();
    let mut sandbox = manifest(&stream, 60);
    sandbox.input.stream.sandbox_id = "foreign-sandbox".into();
    let bucket = manifest(&stream, 120);

    for invalid in [issuer, sandbox, bucket] {
        let (bytes, head) = encode(&invalid);
        assert!(matches!(
            decode_previous_measured_evidence(&bytes, &stream, 60, &head, fields, |_| {
                panic!("foreign retained identity must not read support")
            }),
            Err(MeasuredReplayReadError::Corrupt)
        ));
    }
}

#[test]
fn refresh_revocation_projects_the_retained_and_current_storage_fields() {
    use cma_usage::{
        measured_replay::invalidates_measured_bindings,
        sandbox_metrics::{BindingKind, ProofStatus},
    };

    let stream = stream();
    let prior = Binding {
        id: "retained-binding".into(),
        schema_version: 1,
        revision: 7,
        deployment: "deployment".into(),
        cluster: "cluster".into(),
        namespace: "namespace".into(),
        native_sandbox_uid: "native-sandbox".into(),
        claim_uid: "claim".into(),
        sandbox_id: stream.sandbox_id.clone(),
        owner_subject: stream.owner.clone(),
        pod_name: None,
        pod_uid: None,
        runtime_container_id: None,
        restart_count: None,
        runtime_generation: None,
        volume_name: "volume".into(),
        volume_uid: "volume-uid".into(),
        kind: BindingKind::Home,
        cpu_limit_cores: None,
        memory_limit_bytes: None,
        valid_from: 60,
        valid_until: None,
        observed_at: 120,
        proof_version: 1,
        proof_status: ProofStatus::Verified,
    };
    let mut revoke = Binding {
        revision: 8,
        proof_status: ProofStatus::Unattributed,
        ..prior.clone()
    };
    let previous = std::slice::from_ref(&prior);
    assert!(invalidates_measured_bindings(
        previous,
        std::slice::from_ref(&revoke),
        &stream,
        2
    ));
    assert!(!invalidates_measured_bindings(
        previous,
        std::slice::from_ref(&revoke),
        &stream,
        0
    ));

    revoke.namespace = "foreign-namespace".into();
    assert!(!invalidates_measured_bindings(
        previous,
        std::slice::from_ref(&revoke),
        &stream,
        2
    ));
    revoke.namespace = prior.namespace.clone();
    revoke.owner_subject = "other-owner".into();
    assert!(!invalidates_measured_bindings(
        previous,
        std::slice::from_ref(&revoke),
        &stream,
        2
    ));
}

#[test]
fn refresh_checks_retained_evidence_before_requesting_current_segments() {
    use cma_usage::measured_replay::{measured_refresh_hold, MeasuredRefreshInput};
    use std::cell::Cell;

    let stream = stream();
    let manifest = manifest(&stream, 60);
    let (bytes, head) = encode(&manifest);
    let previous =
        decode_previous_measured_evidence(&bytes, &stream, 60, &head, fields, |_| Vec::new())
            .unwrap();
    let input = || MeasuredRefreshInput {
        stream: &stream,
        minute: 60,
        predecessor: None,
        previous: None,
        bindings: &[],
        frozen: manifest.frozen.as_ref(),
        complete: false,
    };
    let unexpected = || panic!("current segments must not be read before refresh comparison");
    assert_eq!(measured_refresh_hold(input(), unexpected).unwrap(), None);
    assert!(matches!(
        measured_refresh_hold(
            MeasuredRefreshInput {
                predecessor: Some(&head),
                ..input()
            },
            unexpected,
        ),
        Err(MeasuredReplayReadError::Corrupt)
    ));
    assert_eq!(
        measured_refresh_hold(
            MeasuredRefreshInput {
                predecessor: Some(&head),
                previous: Some(&previous),
                ..input()
            },
            unexpected,
        )
        .unwrap()
        .as_deref(),
        Some("refresh_source_unavailable"),
    );

    let calls = Cell::new(0);
    assert_eq!(
        measured_refresh_hold(
            MeasuredRefreshInput {
                predecessor: Some(&head),
                previous: Some(&previous),
                complete: true,
                ..input()
            },
            || {
                calls.set(calls.get() + 1);
                Vec::new()
            },
        )
        .unwrap(),
        None,
    );
    assert_eq!(calls.get(), 1);
}
